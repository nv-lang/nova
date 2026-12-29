//! Plan 124.9 F.1 ([M-124.9-nested-record-literal-codegen]): nested
//! record-literal per-field type inference.
//!
//! Root cause guarded here: when a field value is itself an anonymous
//! record literal, the parent emitter's `expected_record_type` (the OUTER
//! struct) leaked into the nested literal, allocating the outer type
//! instead of the field's declared type. `emit_record_field_value` now
//! scopes `expected_record_type` to the field's declared struct type.
use super::CEmitter;
use crate::ast::{Expr, ExprKind, RecordLitField};
use crate::diag::Span;
use std::collections::HashMap;

fn span() -> Span { Span::dummy() }

fn int_lit(n: i64) -> Expr {
    Expr::new(ExprKind::IntLit(n), span())
}

fn typed_lit(name: &str, fields: Vec<RecordLitField>) -> Expr {
    Expr::new(
        ExprKind::RecordLit {
            type_name: Some(vec![name.to_string()]),
            fields,
            inferred_map_v: None,
            inferred_target_type: None,
        },
        span(),
    )
}

fn anon_lit(fields: Vec<RecordLitField>) -> Expr {
    Expr::new(
        ExprKind::RecordLit {
            type_name: None,
            fields,
            inferred_map_v: None,
            inferred_target_type: None,
        },
        span(),
    )
}

fn field(name: &str, value: Expr) -> RecordLitField {
    RecordLitField {
        name: name.to_string(),
        value: Some(value),
        is_spread: false,
        shorthand_id: Default::default(),
        at_shorthand: false,
        span: span(),
    }
}

fn add_schema(e: &mut CEmitter, name: &str, fields: &[(&str, &str)]) {
    let mut schema = HashMap::new();
    for (f, ty) in fields {
        schema.insert(f.to_string(), ty.to_string());
    }
    e.record_schemas.insert(name.to_string(), schema);
}

fn emitter_4level() -> CEmitter {
    let mut e = CEmitter::new();
    add_schema(&mut e, "D", &[("value", "nova_int")]);
    add_schema(&mut e, "C", &[("d", "Nova_D*")]);
    add_schema(&mut e, "B", &[("c", "Nova_C*")]);
    add_schema(&mut e, "A", &[("b", "Nova_B*")]);
    e
}

fn fields_d(n: i64) -> Vec<RecordLitField> {
    vec![field("value", int_lit(n))]
}

#[test]
fn two_level_typed_allocates_per_field_type() {
    let mut e = emitter_4level();
    let fields = vec![field("c",
        typed_lit("C", vec![field("d",
            typed_lit("D", fields_d(0)))]))];
    let tmp = e.emit_record_lit(Some(&["B".to_string()]), &fields, span())
        .expect("emit ok");
    assert!(e.out.contains("Nova_B*"), "must alloc Nova_B: {}", e.out);
    assert!(e.out.contains("Nova_C*"), "must alloc Nova_C: {}", e.out);
    assert!(e.out.contains("Nova_D*"), "must alloc Nova_D: {}", e.out);
    assert_eq!(e.var_types.get(&tmp).map(|s| s.as_str()), Some("Nova_B*"));
}

#[test]
fn three_level_typed_allocates_per_field_type() {
    let mut e = emitter_4level();
    let fields = vec![field("b",
        typed_lit("B", vec![field("c",
            typed_lit("C", vec![field("d",
                typed_lit("D", fields_d(7)))]))]))];
    let _ = e.emit_record_lit(Some(&["A".to_string()]), &fields, span())
        .expect("emit ok");
    for t in ["Nova_A*", "Nova_B*", "Nova_C*", "Nova_D*"] {
        assert!(e.out.contains(t), "must alloc {}: {}", t, e.out);
    }
    let a_allocs = e.out.matches("(Nova_A*)nova_alloc").count();
    assert_eq!(a_allocs, 1, "Nova_A allocated exactly once: {}", e.out);
}

#[test]
fn four_level_typed_no_outer_type_duplication() {
    let mut e = emitter_4level();
    let fields = vec![field("b",
        typed_lit("B", vec![field("c",
            typed_lit("C", vec![field("d",
                typed_lit("D", fields_d(42)))]))]))];
    let _ = e.emit_record_lit(Some(&["A".to_string()]), &fields, span())
        .expect("emit ok");
    for t in ["Nova_A*", "Nova_B*", "Nova_C*", "Nova_D*"] {
        let n = e.out.matches(&format!("({})nova_alloc", t)).count();
        assert_eq!(n, 1, "{} must alloc exactly once, got {}: {}", t, n, e.out);
    }
    assert!(e.out.contains("->value = ((nova_int)42LL)"),
        "innermost value=42 must be written: {}", e.out);
}

#[test]
fn anonymous_nested_literal_uses_field_type_not_outer() {
    let mut e = emitter_4level();
    let fields = vec![field("c",
        anon_lit(vec![field("d",
            anon_lit(vec![field("value", int_lit(0))]))]))];
    let _ = e.emit_record_lit(Some(&["B".to_string()]), &fields, span())
        .expect("emit ok");
    assert_eq!(e.out.matches("(Nova_B*)nova_alloc").count(), 1,
        "Nova_B allocated exactly once (no outer-type leak): {}", e.out);
    assert!(e.out.contains("(Nova_C*)nova_alloc"),
        "anonymous nested literal resolves to field type Nova_C: {}", e.out);
    assert!(e.out.contains("(Nova_D*)nova_alloc"),
        "deeper anonymous literal resolves to field type Nova_D: {}", e.out);
}

#[test]
fn field_name_collides_with_outer_type_name() {
    let mut e = CEmitter::new();
    add_schema(&mut e, "Inner", &[("value", "nova_int")]);
    add_schema(&mut e, "B", &[("b", "Nova_Inner*")]);
    let fields = vec![field("b",
        anon_lit(vec![field("value", int_lit(5))]))];
    let _ = e.emit_record_lit(Some(&["B".to_string()]), &fields, span())
        .expect("emit ok");
    assert_eq!(e.out.matches("(Nova_B*)nova_alloc").count(), 1,
        "outer Nova_B once: {}", e.out);
    assert_eq!(e.out.matches("(Nova_Inner*)nova_alloc").count(), 1,
        "nested anonymous literal resolves to field type Nova_Inner: {}", e.out);
}

#[test]
fn expected_record_type_restored_after_field_emit() {
    let mut e = emitter_4level();
    assert!(e.expected_record_type.is_none());
    let fields = vec![field("b",
        typed_lit("B", vec![field("c",
            typed_lit("C", vec![field("d",
                typed_lit("D", fields_d(1)))]))]))];
    let _ = e.emit_record_lit(Some(&["A".to_string()]), &fields, span())
        .expect("emit ok");
    assert!(e.expected_record_type.is_none(),
        "expected_record_type restored after nested emit");
}
