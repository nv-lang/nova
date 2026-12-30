//! C symbols for specialized functions and methods.

use std::fmt::Write as _;

impl super::CEmitter {
    pub(super) fn compute_mono_name(base: &str, type_subst: &[(String, String)]) -> String {
        let mut name = base.to_owned();
        for (index, (_, ty)) in type_subst.iter().enumerate() {
            name.push_str(if index == 0 { "____" } else { "__" });
            push_argument(&mut name, ty);
        }
        name
    }
}

fn push_argument(name: &mut String, ty: &str) {
    let stem = ty.trim_end_matches('*');
    // Keep the original spelling when the separators and pointer suffix can
    // be read back uniquely. A digit starts the escaped form, outside the
    // alphabet of initial characters used by the plain form.
    if stem.starts_with(|c: char| c.is_ascii_alphabetic())
        && stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !stem.contains("__")
        && !stem.ends_with('_')
        && !stem.ends_with("_p")
    {
        name.push_str(stem);
        for _ in stem.len()..ty.len() {
            name.push_str("_p");
        }
    } else {
        name.push('0');
        for byte in ty.bytes() {
            write!(name, "{byte:02x}").expect("writing to a String");
        }
    }
}

// A leading digit outside the legacy type-name alphabet marks a framed list.
// Identifier payloads are copied verbatim, so wrapping an instance adds only
// a frame header. Hex is reserved for C spellings that cannot be identifiers.
const FRAMED_ARGS: &str = "0m";

fn identifier_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn identifier_bytes(stem: &str) -> bool {
    !stem.is_empty() && stem.bytes().all(identifier_byte)
}

fn legacy_type_argument(ty: &str, single: bool) -> bool {
    let stem = ty.trim_end_matches('*');
    let pointers = ty.len() - stem.len();
    let nested = stem.contains("____");
    // Tuple elements carry their own lengths. A tuple ending in `_p`
    // cannot also be a tuple after removing that suffix.
    let tuple = single
        && stem.starts_with("_NovaTuple_")
        && super::CEmitter::parse_mono_tuple_elements(stem).is_some();
    // Generic heap instances use one trailing pointer outside the type
    // name. Keep that ABI spelling, reserving extra levels for framing.
    let heap_instance = nested && stem.starts_with("Nova_") && pointers == 1;
    identifier_bytes(stem)
        && !stem.starts_with(|c: char| c.is_ascii_digit())
        && (!stem.ends_with("_p") || tuple || heap_instance)
        && (!nested || pointers <= 1)
        && !stem.contains("____0m")
        && (single
            || (!stem.starts_with('_')
                && !stem.ends_with('_')
                && !stem.replace("____", "").contains("__")))
}

impl super::CEmitter {
    pub(super) fn type_argument_suffix(args: &[String]) -> String {
        if args
            .iter()
            .all(|ty| legacy_type_argument(ty, args.len() == 1))
        {
            return Self::legacy_type_argument_suffix(args);
        }
        let mut suffix = FRAMED_ARGS.to_owned();
        for ty in args {
            let stem = ty.trim_end_matches('*');
            if identifier_bytes(stem) {
                write!(suffix, "i{}_{}_", stem.len(), ty.len() - stem.len()).unwrap();
                suffix.push_str(stem);
            } else {
                // Raw C types can contain nested instance names, e.g.
                // `const Nova_Pair____...*`. Only hex-encode punctuation
                // and non-ASCII bytes, leaving identifier runs intact.
                let runs = || {
                    ty.as_bytes()
                        .chunk_by(|a, b| identifier_byte(*a) == identifier_byte(*b))
                };
                write!(suffix, "x{}_", runs().count()).unwrap();
                for run in runs() {
                    if identifier_byte(run[0]) {
                        write!(suffix, "i{}_", run.len()).unwrap();
                        suffix.push_str(std::str::from_utf8(run).unwrap());
                    } else {
                        write!(suffix, "x{}_", run.len() * 2).unwrap();
                        for byte in run {
                            write!(suffix, "{byte:02x}").unwrap();
                        }
                    }
                }
            }
        }
        suffix
    }

    pub(super) fn legacy_type_argument_suffix(args: &[String]) -> String {
        args.iter()
            .map(|ty| Self::sanitize_c_for_ident(ty))
            .collect::<Vec<_>>()
            .join("__")
    }

    pub(crate) fn decode_framed_type_arguments(suffix: &str) -> Option<Vec<String>> {
        fn number(input: &mut &str) -> Option<usize> {
            let (n, tail) = input.split_once('_')?;
            *input = tail;
            n.parse().ok()
        }

        fn take<'a>(input: &mut &'a str, len: usize) -> Option<&'a str> {
            let (payload, rest) = input.split_at_checked(len)?;
            *input = rest;
            Some(payload)
        }

        let mut input = suffix.strip_prefix(FRAMED_ARGS)?;
        let mut args = Vec::new();
        while !input.is_empty() {
            let mode = take(&mut input, 1)?;
            let len = number(&mut input)?;
            let arg = match mode {
                "i" => {
                    let pointers = number(&mut input)?;
                    let stem = take(&mut input, len)?;
                    if !identifier_bytes(stem) {
                        return None;
                    }
                    let mut arg = stem.to_owned();
                    arg.try_reserve(pointers).ok()?;
                    arg.extend(std::iter::repeat_n('*', pointers));
                    arg
                }
                "x" => {
                    let mut bytes = Vec::new();
                    for _ in 0..len {
                        let mode = take(&mut input, 1)?;
                        let size = number(&mut input)?;
                        let run = take(&mut input, size)?;
                        match mode {
                            "i" if identifier_bytes(run) => bytes.extend_from_slice(run.as_bytes()),
                            "x" => bytes.extend(decode_hex(run)?),
                            _ => return None,
                        }
                    }
                    String::from_utf8(bytes).ok()?
                }
                _ => return None,
            };
            args.push(arg);
        }

        (!args.is_empty()).then_some(args)
    }
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.is_ascii() || hex.len() % 2 != 0 {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::CEmitter;

    fn name(args: &[&str]) -> String {
        let subst = args
            .iter()
            .map(|ty| (String::new(), (*ty).into()))
            .collect::<Vec<_>>();
        CEmitter::compute_mono_name("Nova_Box____nova_int_method_pick", &subst)
    }

    fn decode(name: &str) -> Vec<String> {
        let (_, suffix) = name.rsplit_once("____").unwrap();
        suffix
            .split("__")
            .map(|arg| {
                if let Some(hex) = arg.strip_prefix('0') {
                    String::from_utf8(super::decode_hex(hex).unwrap()).unwrap()
                } else {
                    let stem = arg.trim_end_matches("_p");
                    format!("{stem}{}", "*".repeat((arg.len() - stem.len()) / 2))
                }
            })
            .collect()
    }

    #[test]
    fn framed_type_arguments_keep_boundaries_and_grow_additively() {
        let left = ["NovaValue_Alpha", "NovaValue_Beta__NovaValue_Gamma"].map(str::to_owned);
        let right = ["NovaValue_Alpha__NovaValue_Beta", "NovaValue_Gamma"].map(str::to_owned);
        let encode = CEmitter::type_argument_suffix;
        let decode = CEmitter::decode_framed_type_arguments;
        assert_ne!(encode(&left), encode(&right));
        for args in [left, right] {
            assert_eq!(decode(&encode(&args)).as_deref(), Some(args.as_slice()));
        }
        let plain = ["NovaValue_Alpha*".to_owned(), "nova_int".to_owned()];
        assert_eq!(encode(&plain), "NovaValue_Alpha_p__nova_int");
        assert_ne!(
            encode(&plain[..1]),
            encode(&["NovaValue_Alpha_p".to_owned()])
        );
        let compound = ["const NovaValue_Alpha*".to_owned()];
        assert_eq!(
            decode(&encode(&compound)).as_deref(),
            Some(compound.as_slice())
        );

        let mut inner = "NovaValue_Alpha__NovaValue_Beta".to_owned();
        for _ in 0..10 {
            let args = [inner, "nova_int".to_owned()];
            let suffix = encode(&args);
            assert_eq!(decode(&suffix).as_deref(), Some(args.as_slice()));
            inner = format!("NovaValue_Pair____{suffix}");
            assert!(inner.len() <= args[0].len() + 55);
        }
        assert!(inner.len() < 585);
        for _ in 0..10 {
            let args = [format!("const {inner}*")];
            let suffix = encode(&args);
            assert_eq!(decode(&suffix).as_deref(), Some(args.as_slice()));
            let outer = format!("Nova_Pair____{suffix}");
            assert!(outer.len() <= inner.len() + 55);
            inner = outer;
        }
    }

    #[test]
    fn mono_arguments_round_trip() {
        for args in [
            &["NovaValue_Alpha", "NovaValue_Beta__NovaValue_Gamma"][..],
            &["NovaValue_Alpha__NovaValue_Beta", "NovaValue_Gamma"],
            &["Nova_Box*", "Nova_Box_p", "Nova_Box_p*", "Nova_Box**"],
            &["Nova_A_", "_NovaTuple_2_8_nova_int_8_nova_int"],
            &["Nova_Vec____NovaValue_A__NovaValue_B*", "int (*)(int, int)"],
            &["Nova_Пример", "0", ""],
        ] {
            let encoded = name(args);
            assert!(encoded
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_'));
            assert_eq!(decode(&encoded), args);
        }
        assert_eq!(
            name(&["nova_int", "Nova_Box*"]),
            "Nova_Box____nova_int_method_pick____nova_int__Nova_Box_p",
        );
        assert_ne!(name(&["Nova_Box*"]), name(&["Nova_Box_p"]));
        assert_eq!(name(&[]), "Nova_Box____nova_int_method_pick");
    }
}
