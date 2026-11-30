//! Registry 221.1 №TBD (MSVC port): a file-scope scalar `const` that reads another
//! one is emitted as that const's LITERAL, never as its identifier.
//!
//! Why: MSVC in C mode does not treat a `const int` VARIABLE as a constant
//! expression -- `static const nova_int B = (A) - ((nova_int)64LL);` is C2099
//! "initializer is not a constant" (gcc/clang fold it, so Linux/clang CI never
//! saw it). `p1418_exit_process_immediate`, lines 3709-3710 of the generated C:
//! `const FLOAT_POW5_INV_BITCOUNT = DOUBLE_POW5_INV_BITCOUNT - 64` (std/runtime/
//! fmt_buf/pow5_split_table.nv, pulled into every CU) -- CI Windows job
//! "nova test std/os on windows-latest", wave 1916.
//!
//! What is foldable: an integer/double const whose initialiser is literals and
//! `+ - * / % & | ^ << >>`, unary `- ~`, over literals and over ALREADY recorded
//! consts OF THE SAME C type. A read of a recorded const becomes the literal of
//! its own type and value -- interchangeable with the name, so the C promotions
//! around it are unchanged. Everything else (records, strings, lazy consts, other
//! types, a division that is not a value) is referenced by name as before.
//! Only FILE-scope consts are recorded (`emit_const_decl`, `emit_assoc_const_entry`):
//! a scope-local `const X` may shadow a module `X`, so nothing folds there.

use super::emit_c::CEmitter;
use crate::ast::{Expr, ExprKind, UnOp};

impl CEmitter {
    /// №TBD (MSVC port): remember a FILE-scope scalar const as a foldable value when
    /// its initialiser is a literal (or literal arithmetic over recorded consts) of an
    /// integer or double type. Records nothing for anything else.
    pub(crate) fn note_file_const_value(&mut self, sym: &str, ty_c: &str, value: &Expr) {
        if !Self::file_const_type_is_foldable(ty_c) {
            return;
        }
        if let Some(v) = self.file_const_value(value, ty_c) {
            self.file_const_values.insert(sym.to_string(), (ty_c.to_string(), v));
        }
    }

    fn file_const_type_is_foldable(ty_c: &str) -> bool {
        matches!(
            ty_c,
            "nova_int"
                | "int8_t"
                | "int16_t"
                | "int32_t"
                | "int64_t"
                | "nova_uint"
                | "uint8_t"
                | "uint16_t"
                | "uint32_t"
                | "uint64_t"
                | "nova_byte"
                | "nova_char"
                | "double"
        )
    }

    /// The value of a const initialiser made of integer/double literals, unary `-`/`~`/
    /// `!` (not folded), and `+ - * / % & | ^ << >>` over those and over ALREADY recorded file-scope
    /// consts OF THE SAME TYPE (so every operation is computed in one C type, exactly as
    /// the compiler would). `None` for anything else -- the caller keeps the expression.
    fn file_const_value(&self, expr: &Expr, ty_c: &str) -> Option<FileConstValue> {
        use crate::ast::BinOp;
        if !Self::file_const_type_is_foldable(ty_c) {
            return None;
        }
        let val = |e: &Expr| self.file_const_value(e, ty_c);
        let int = |e: &Expr| match val(e)? {
            FileConstValue::Int(n) => Some(n),
            FileConstValue::Float(_) => None,
        };
        let bin_int = |op: &BinOp, l: &Expr, r: &Expr| -> Option<i64> {
            let a = int(l)?;
            let b = int(r)?;
            Some(match op {
                BinOp::Add => a.checked_add(b)?,
                BinOp::Sub => a.checked_sub(b)?,
                BinOp::Mul => a.checked_mul(b)?,
                BinOp::Div => a.checked_div(b)?,
                BinOp::Mod => a.checked_rem(b)?,
                BinOp::BitAnd => a & b,
                BinOp::BitOr => a | b,
                BinOp::BitXor => a ^ b,
                BinOp::Shl => a.checked_shl(u32::try_from(b).ok()?)?,
                BinOp::Shr => a.checked_shr(u32::try_from(b).ok()?)?,
                _ => return None,
            })
        };
        match &expr.kind {
            ExprKind::IntLit(n) => Some(FileConstValue::Int(*n)),
            ExprKind::FloatLit(f) if ty_c == "double" && f.is_finite() => Some(FileConstValue::Float(*f)),
            ExprKind::Unary { op, operand } => match op {
                UnOp::Neg => match val(operand)? {
                    FileConstValue::Int(n) => Some(FileConstValue::Int(n.checked_neg()?)),
                    FileConstValue::Float(f) => Some(FileConstValue::Float(-f)),
                },
                UnOp::BitNot => Some(FileConstValue::Int(!int(operand)?)),
                _ => None,
            },
            ExprKind::Binary { op, left, right } => match ty_c {
                "double" => {
                    let a = match val(left)? {
                        FileConstValue::Float(f) => f,
                        FileConstValue::Int(_) => return None,
                    };
                    let b = match val(right)? {
                        FileConstValue::Float(f) => f,
                        FileConstValue::Int(_) => return None,
                    };
                    let r = match op {
                        BinOp::Add => a + b,
                        BinOp::Sub => a - b,
                        BinOp::Mul => a * b,
                        BinOp::Div => a / b,
                        _ => return None,
                    };
                    r.is_finite().then_some(FileConstValue::Float(r))
                }
                _ => Some(FileConstValue::Int(bin_int(op, left, right)?)),
            },
            // A reference: only an already recorded const of the very same C type (the
            // definition was emitted earlier -- a C identifier read before its
            // declaration would not compile either).
            ExprKind::Ident(name) => {
                let sym = self.const_ref_c_name(expr.span.file_id, name);
                match self.file_const_values.get(&sym)? {
                    (t, v) if t == ty_c => Some(v.clone()),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The replacement for a const-initialiser `Ident` read: the literal of a
    /// recorded file-scope const, `None` when the name must be emitted.
    pub(super) fn fold_const_ident(&self, expr: &Expr) -> Option<String> {
        if self.file_const_fold_depth != 0 {
            return None;
        }
        let name = match &expr.kind {
            ExprKind::Ident(name) => name,
            _ => return None,
        };
        let sym = self.const_ref_c_name(expr.span.file_id, name);
        let (ty, v) = self.file_const_values.get(&sym)?;
        Some(v.literal(ty))
    }
    }

/// №TBD (MSVC port): the known value of a file-scope scalar const (`file_const_values`).
#[derive(Clone, Copy)]
pub(crate) enum FileConstValue {
    Int(i64),
    Float(f64),
}

impl FileConstValue {
    /// The literal text of exactly the C type and value the const's own
    /// definition carries (`emit_typed_int_literal` / the `FloatLit` arm of
    /// `emit_const_expr`), so a folded read is interchangeable with the name.
    pub(crate) fn literal(&self, ty_c: &str) -> String {
        match self {
            FileConstValue::Int(n) => CEmitter::emit_typed_int_literal(*n, ty_c),
            FileConstValue::Float(f) => CEmitter::format_const_float(f),
        }
    }
}


#[cfg(test)]
mod tests {
    //! Registry 221.1 №TBD (MSVC port): a file-scope scalar `const` reading another
    //! one is emitted as that const's LITERAL, never as its identifier -- MSVC in C
    //! mode rejects `static const nova_int B = (A) - ((nova_int)64LL);` with C2099
    //! (`p1418_exit_process_immediate`, lines 3709-3710 of the generated C).
    use super::CEmitter;
    use crate::ast::{BinOp, Expr, ExprKind};
    use crate::diag::Span;

    fn expr(kind: ExprKind) -> Expr {
        Expr { kind, span: Span::dummy(), id: crate::ast::ExprId::UNSET, debug_only: false }
    }

    fn int(n: i64) -> Expr { expr(ExprKind::IntLit(n)) }
    fn ident(n: &str) -> Expr { expr(ExprKind::Ident(n.to_string())) }
    fn binary(op: BinOp, l: Expr, r: Expr) -> Expr {
        expr(ExprKind::Binary { op, left: Box::new(l), right: Box::new(r) })
    }

    /// An emitter that has already DEFINED `const <name> <ty_c> = <value>` (what
    /// `emit_const_decl` does on its static path).
    /// The C identifier a bare read of `name` resolves to (the definition's own).
    fn e_sym(name: &str) -> String {
        CEmitter::new().const_ref_c_name(Span::dummy().file_id, name)
    }

    fn with_const(name: &str, ty_c: &str, value: Expr) -> CEmitter {
        let mut e = CEmitter::new();
        let sym = e_sym(name).to_string();
        e.note_file_const_value(&sym, ty_c, &value);
        e
    }

    #[test]
    fn same_type_reference_becomes_a_literal() {
        let mut e = with_const("DOUBLE_B", "nova_int", int(125));
        let d = e.emit_const_expr_typed(&binary(BinOp::Sub, ident("DOUBLE_B"), int(64)), Some("nova_int"));
        assert_eq!(d.unwrap(), "((((nova_int)125LL)) - (((nova_int)64LL)))");
    }

    #[test]
    fn chained_and_nested_references_fold() {
        let mut e = with_const("A", "nova_int", int(125));
        // `const B = A - 64`, then `const C = B * 2` -- B's own value is folded
        // from A's before it is recorded.
        e.note_file_const_value(&e_sym("B"), "nova_int",
            &binary(BinOp::Sub, ident("A"), int(64)));
        assert_eq!(e.file_const_values[&e_sym("B")].1.literal("nova_int"),
            "((nova_int)61LL)");
        let c = e.emit_const_expr_typed(&binary(BinOp::Mul, ident("B"), int(2)), Some("nova_int"));
        assert_eq!(c.unwrap(), "((((nova_int)61LL)) * (((nova_int)2LL)))");
    }

    #[test]
    fn untyped_path_folds_to_the_consts_own_type() {
        let mut e = with_const("MASK", "uint32_t", int(0xF0F0));
        assert_eq!(e.emit_const_expr(&ident("MASK")).unwrap(), "((uint32_t)61680U)");
        // A double const keeps the `FloatLit` text of its definition.
        let mut e = with_const("HALF", "double", expr(ExprKind::FloatLit(0.5)));
        assert_eq!(e.emit_const_expr(&ident("HALF")).unwrap(), "0.5");
    }

    #[test]
    fn other_target_type_keeps_the_consts_own_type() {
        // A u32 const read in a nova_int expression keeps its own type: the C
        // promotion of `A >> 1` must stay unsigned.
        // `const B int = A >> 1`: A is read in ITS type, so the shift stays unsigned.
        let mut e = with_const("A", "uint32_t", int(0xFFFF));
        let v = e.emit_const_expr_typed(&binary(BinOp::Shr, ident("A"), int(1)), Some("nova_int"));
        assert_eq!(v.unwrap(), "((((uint32_t)65535U)) >> (((nova_int)1LL)))");
    }

    #[test]
    fn scope_local_const_keeps_the_identifier() {
        // Inside a scope-local `const B = A` a local `const A` may shadow the
        // module one: nothing is folded there.
        let mut e = with_const("A", "nova_int", int(125));
        e.file_const_fold_depth += 1;
        let v = e.emit_const_expr_typed(&ident("A"), Some("nova_int"));
        e.file_const_fold_depth -= 1;
        assert_eq!(v.unwrap(), "A");
        // ... and the same read at file scope folds again.
        assert_eq!(e.emit_const_expr_typed(&ident("A"), Some("nova_int")).unwrap(), "((nova_int)125LL)");
    }

    #[test]
    fn unrecorded_or_undefined_value_is_not_folded() {
        // `A / 0` is not a value: nothing is recorded, the expression is kept.
        let mut e = with_const("A", "nova_int", int(0));
        e.note_file_const_value("nova_B", "nova_int", &binary(BinOp::Div, int(1), ident("A")));
        assert!(!e.file_const_values.contains_key("nova_B"));
        // A reference to a const that was never recorded stays a name.
        assert_eq!(e.emit_const_expr(&ident("MISSING")).unwrap(), "nv_MISSING");
    }
}
