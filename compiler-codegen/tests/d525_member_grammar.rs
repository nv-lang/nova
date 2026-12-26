//! D525: the member grammar of a record family reads into the AST it
//! declares -- the iteration, its conditions with an `else`, the modes of an
//! emit and every form of an attribute read of D520 §4.

use std::path::PathBuf;

fn family(source: &str) -> nova_codegen::ast::TypeDecl {
    let mut module = nova_codegen::parser::parse(source).unwrap_or_else(|d| panic!("parse: {}", d.message));
    module.items.into_iter().find_map(|item| match item {
        nova_codegen::ast::Item::Type(td) if td.name == "Fields" => Some(td),
        _ => None,
    }).expect("Fields is declared")
}

const SOURCE: &str = r#"
module t

export type Fields[T] value {
    head int = 0
    for f in T {
        if Ui in f.attrs {
            ro f Option[Ui] = f.attrs[Ui]
        } else {
            if f.serde.skip && !b {
                -ro f
                mut f str = "x"
                f
                -mut f RowField[T, f.type] = {
                    source: f.name,
                    wire: f.serde.name
                }
                ro f str = f.audit.key
                ro f []Ui = f.attrs.all[Ui]()
                ro f Ui = f.ui
                ro f f.type
            }
        }
    }
    tail str = ""
}

fn main() -> () {}
"#;

#[test]
fn iteration_conditions_and_emits_read_as_written() {
    let td = family(SOURCE);
    let [iteration] = td.iterations.as_slice() else { panic!("one iteration: {:?}", td.iterations.len()) };
    assert_eq!(iteration.var, "f");
    assert_eq!(iteration.before, 1, "the iteration stands after `head` and before `tail`");
    let [nova_codegen::ast::FieldProjection::Cond(cond)] = iteration.body.as_slice() else { panic!("one condition") };
    assert_eq!(cond.then.len(), 1);
    assert_eq!(cond.els.len(), 1);
    // `Ui in f.attrs` is a read of the descriptor, lifted out of the call the
    // membership operator becomes elsewhere.
    let ExprKind::Call { func, args, .. } = &cond.cond.kind else { panic!("a read") };
    assert!(matches!(&func.kind, ExprKind::Ident(n) if n == nova_codegen::ast::FIELD_MEMBERSHIP_READ));
    assert_eq!(args.len(), 2);

    fn emit(p: &nova_codegen::ast::FieldProjection) -> &nova_codegen::ast::FieldEmit {
        match p {
        nova_codegen::ast::FieldProjection::Emit(e) => e,
        nova_codegen::ast::FieldProjection::Cond(_) => panic!("an emit is expected"),
        }
    }
    let some = emit(&cond.then[0]);
    assert_eq!(some.name, "f");
    assert!(matches!(some.ty.as_ref().unwrap().strip_modifiers(), nova_codegen::ast::TypeRef::Named { path, .. } if path.last() == Some(&"Option".to_string())));
    use nova_codegen::ast::{ExprKind, FieldEmitMode as M};
    assert!(matches!(&some.value.as_ref().unwrap().kind, ExprKind::Index { obj, .. }
        if matches!(&obj.kind, ExprKind::Member { name, .. } if name == "attrs")));

    let [inner] = cond.els.as_slice() else { panic!("the `else` has one projection") };
    let nova_codegen::ast::FieldProjection::Cond(inner) = inner else { panic!("a condition in the `else`") };
    assert_eq!(inner.then.len(), 8);
    let modes: Vec<M> = inner.then.iter().map(|p| emit(p).mode).collect();
    assert_eq!(
        modes,
        [M::ClearReadonly, M::SetMutable, M::Carry, M::ClearMutable, M::SetReadonly, M::SetReadonly, M::SetReadonly, M::SetReadonly]
    );
    // `f` alone: the binder carries name, type and mode.
    let bare = emit(&inner.then[2]);
    assert!(bare.ty.is_none() && bare.value.is_none());
    // `RowField[T, f.type] = { … }`: the member's type and a literal of it.
    let lit = emit(&inner.then[3]);
    let nova_codegen::ast::TypeRef::Named { path, generics, .. } = lit.ty.as_ref().unwrap() else { panic!("a named type") };
    assert_eq!(path.as_slice(), ["RowField"]);
    assert_eq!(generics.len(), 2);
    assert!(matches!(&lit.value.as_ref().unwrap().kind, ExprKind::RecordLit { type_name: Some(path), .. } if path.as_slice() == ["RowField"]));
    // `ro f f.type`: the type of the field itself, bare after the binder.
    let bare_type = emit(&inner.then[7]);
    assert!(bare_type.value.is_none());
    assert!(matches!(bare_type.ty.as_ref().unwrap().strip_modifiers(), nova_codegen::ast::TypeRef::Named { path, .. } if path.as_slice() == ["f", "type"]));
}

#[test]
fn a_variant_of_a_sum_refuses_the_iteration() {
    let err = nova_codegen::parser::parse("module t\ntype Shape enum\n    | A {\n        for f in T { f }\n    }\n    | B int\n").err();
    let message = err.map(|d| d.message).unwrap_or_default();
    assert!(message.contains("E_FIELD_ITERATION_MEMBER"), "{message}");
}
