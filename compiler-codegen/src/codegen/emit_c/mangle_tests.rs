//! Plan 81 Ф.6.2 (D134): unit-тесты схемы symbol mangling.
use super::CEmitter;

#[test]
fn mangles_with_module_path() {
    let got = CEmitter::mangle_free_fn(
        &["nova_tests".to_string(), "plan79".to_string()],
        "want_int",
    );
    assert_eq!(got, "nova_fn_10nova_tests6plan798want_int");
}

#[test]
fn length_prefix_is_unambiguous() {
    // snake_case-сегмент с `_` внутри: разделитель `_` был бы
    // неоднозначен — длина-префикс разводит границы.
    let a = CEmitter::mangle_free_fn(&["a".to_string()], "b_c");
    let b = CEmitter::mangle_free_fn(&["a_b".to_string()], "c");
    assert_eq!(a, "nova_fn_1a3b_c");
    assert_eq!(b, "nova_fn_3a_b1c");
    assert_ne!(a, b);
}

#[test]
fn long_name_truncated_with_hash() {
    let seg = "x".repeat(300);
    let got = CEmitter::mangle_free_fn(&[seg], "f");
    assert!(got.len() <= 240, "len = {}", got.len());
    assert!(got.contains("_h"));
}
