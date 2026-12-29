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
                    let bytes = (0..hex.len())
                        .step_by(2)
                        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                        .collect();
                    String::from_utf8(bytes).unwrap()
                } else {
                    let stem = arg.trim_end_matches("_p");
                    format!("{stem}{}", "*".repeat((arg.len() - stem.len()) / 2))
                }
            })
            .collect()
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
