//! Registry 221.1 №2593 (D485 §3): a constant integer expression as a `loop` exit
//! takes the type of the position when its exact value fits, as a bare literal does.
//!
//! Before: a `loop` at a typed position was judged by the type its exits joined to.
//! That type is `int` whenever an exit is a constant integer expression
//! (`loop { break 300 - 45 }`), so the loop was refused with `E_IMPLICIT_NARROWING`
//! in every typed position, while a bare literal exit alone was fine (`literal_tails`).
//! D489 names both: a literal AND an untyped constant expression of literals take the
//! position's type when their exact value is representable in it, else it is a
//! compile error.
//!
//! What is constant here: integer literals joined by `+ - * / % << >> & | ^` and a
//! leading `-`. No name, call, float or comparison: `1 < 2` is a `bool` value of its
//! own, `n - 45` an `int` one, and both keep the judgement they always had.
//!
//! The value is exact (`const_int_value`, D489 "exact value"): `i128` arithmetic with
//! every operation checked. A literal is stored as the lexer read it, in an `i64`:
//! a negative stored field is a lexeme written above `i64::MAX` and is read back as
//! the `u64` it names, never as a negative number; the sign of a negative constant is
//! its own `Unary` node. So `18446744073709551615 - 1` is 18446744073709551614 and
//! `18446744073709551615 / 2` is 9223372036854775807. A constant with no value
//! (`1 << 64`, `1 / 0`, a product beyond `i128`) is not proven and takes no sized
//! type: it keeps the structural judgement it always had.
//!
//! The operands are not retyped: `300` and `45` stay `int` and only the value takes
//! the position's type. `(255 + 1) - 1` into `u8` is 255, not an overflow of `u8`:
//! the emitter materializes the proven value through the `proven_const_values`
//! channel (the expression's `ExprId` to its exact value, written only where the
//! checker judged that value against a position's type) and computes nothing.
//!
//! A constructor exit is judged as the same value written directly at the
//! position: `assignable`'s payload door range-checks a bare literal, a constant
//! integer expression (by its exact value) and a value made of literals (an `if` of
//! them) against the element type, and a loop hands every valued exit of its tail
//! chain -- a constructor payload, an `if`/`match`/block value, a nested loop -- to
//! that door (`exit_refusal`). The type a materialization writes over a payload is
//! not a check: before, `loop { break Some(256) }` at an `Option[u8]` position
//! passed while the direct `Some(256)` was refused.
//!
//! A loop with any other exit is not judged by value here: its names belong to the
//! scope inside the loop, and the walk that gave the loop its type saw that scope.
//! Such a loop keeps its structural judgement; a constant exit beside a typed one is
//! as flexible as a bare literal when the exits join (`break 300 - 45` beside a `u8`
//! exit joins to `u8`, beside an `int` one to `int`).

use super::*;

fn is_int_const_expr(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::IntLit(_) => true,
        ExprKind::Unary { op: UnOp::Neg, operand } => is_int_const_expr(operand),
        ExprKind::Binary { op, left, right } => {
            matches!(
                op,
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod
                    | BinOp::Shl | BinOp::Shr | BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor
            ) && is_int_const_expr(left) && is_int_const_expr(right)
        }
        _ => false,
    }
}

/// The number a written integer literal names. The lexer stores it in an `i64`; a
/// negative field is a lexeme above `i64::MAX` (bit 63 set), read back as the `u64`
/// it was written as. Widening to `u64` first keeps every bit.
fn lexeme_value(stored: i64) -> i128 {
    if stored < 0 {
        i128::from(stored as u64)
    } else {
        i128::from(stored)
    }
}

/// The exact value of a constant integer expression, or `None` when it has none
/// the checker can prove: a division or remainder by zero, a shift by 64 or more
/// (undefined for the `int` operands it is otherwise computed with), an operation
/// whose exact result does not fit `i128`.
pub(crate) fn const_int_value(e: &Expr) -> Option<i128> {
    // Evaluate each operand once. The fallback arms below reject typed
    // operands and unsupported operators without rescanning the subtree.
    match &e.kind {
        ExprKind::IntLit(v) => Some(lexeme_value(*v)),
        ExprKind::Unary { op: UnOp::Neg, operand } => const_int_value(operand)?.checked_neg(),
        ExprKind::Binary { op, left, right } => {
            let l = const_int_value(left)?;
            let r = const_int_value(right)?;
            // A count is the one an `int` operand is defined for (0..64); a wider
            // or negative one gives the expression no value.
            let count = |n: i128| u32::try_from(n).ok().filter(|n| *n < 64);
            // A left shift is a multiplication by a power of two, checked for the
            // bits the result would lose: `checked_shl` alone only checks the
            // count, so `(3 << 63) << 63` came out as a negative `i128`.
            let power = |n: u32| 1_i128 << n;
            match op {
                BinOp::Add => l.checked_add(r),
                BinOp::Sub => l.checked_sub(r),
                BinOp::Mul => l.checked_mul(r),
                BinOp::Div => l.checked_div(r),
                BinOp::Mod => l.checked_rem(r),
                BinOp::Shl => count(r).and_then(|n| l.checked_mul(power(n))),
                // A right shift of a signed operand fills with its sign, as the
                // emitted `>>` does: `-7 >> 1` is -4, where a division gives -3.
                // A literal written above `i64::MAX` is positive here (`u64`).
                BinOp::Shr => count(r).and_then(|n| l.checked_shr(n)),
                BinOp::BitAnd => Some(l & r),
                BinOp::BitOr => Some(l | r),
                BinOp::BitXor => Some(l ^ r),
                _ => None,
            }
        }
        _ => None,
    }
}

/// A constant integer expression that is not a bare literal.
pub(crate) fn is_computed_exit(e: &Expr) -> bool {
    is_int_const_expr(e) && TypeCheckCtx::bare_int_literal_value(e).is_none()
}

/// The value a `loop` exit hands to its position when the exit has no type of its
/// own: a bare literal first (it keeps the `i128` width negating `i64::MIN` needs,
/// and its contract is unchanged), then a constant integer expression. `None` for
/// anything with a type of its own and for a constant with no exact value.
pub(super) fn exit_value(e: &Expr) -> Option<i128> {
    if !is_int_const_expr(e) {
        return None;
    }
    TypeCheckCtx::bare_int_literal_value(e).or_else(|| const_int_value(e))
}

/// The diagnostic suffix of an exact constant value that does not fit an int-family
/// type: the same `lit_range_check` text a literal gets for a sized type, and the
/// bounds of the `i64`/`u64` a wide default is (D227 Rule 1 exempts a bare literal
/// from them; a computed value above `i64::MAX` is not a bare literal). `None` when
/// the value fits or the target is not an int-family type.
pub(super) fn const_range_check(value: i128, target: &ResolvedType) -> Option<String> {
    match target.int_name() {
        Some(name @ ("i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64")) => {
            lit_range_check(value, name)
        }
        Some("int") => {
            if value > i128::from(i64::MAX) {
                Some(format!("{value} > int.MAX ({})", i64::MAX))
            } else if value < i128::from(i64::MIN) {
                Some(format!("{value} < int.MIN ({})", i64::MIN))
            } else {
                None
            }
        }
        Some("uint") => {
            if value < 0 {
                Some(format!("{value} < uint.MIN (0)"))
            } else if value > i128::from(u64::MAX) {
                Some(format!("{value} > uint.MAX ({})", u64::MAX))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// The verdict of an exact constant value at a position: `OutOfRange` with the
/// diagnostic when the value does not fit, `Ok` when it does or the target is not
/// numeric (nothing is proven either way there: the caller's judgement decides).
pub(super) fn const_compat(value: i128, target: &ResolvedType) -> Compat {
    if let Some(msg) = const_range_check(value, target) {
        return Compat::OutOfRange { msg };
    }
    if let ResolvedType::Float { width } = target {
        // #1593: an integer value in a float position only if exact.
        if let Some(msg) = literal_exact::int_literal_into_float(value, *width) {
            return Compat::OutOfRange { msg };
        }
    }
    Compat::Ok
}

/// Does an exact constant value fit the int-family type `target`? `false` for any
/// other type: only an integer position is proven by a value.
pub(super) fn const_fits(value: i128, target: &ResolvedType) -> bool {
    target.int_name().is_some() && const_range_check(value, target).is_none()
}

impl<'a> TypeCheckCtx<'a> {
    /// `assignable`'s door for a `loop` whose every valued exit is a bare integer
    /// literal or a constant integer expression: the loop is those values. `None`
    /// for any other loop -- an exit with a type of its own, or one the position
    /// could not judge (`Compat::Unknown`): nothing unproven passes here, the
    /// loop's own structural judgement decides it.
    pub(super) fn const_exits_compat(
        &self,
        body: &Block,
        expected: &TypeRef,
        expr_gs: &GenericScope,
        exp_gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
    ) -> Option<Compat> {
        let target = ResolvedType::from_type_ref(expected);
        let mut bare_only = true;
        for exit in valued_exits(body)? {
            let value = exit_value(exit)?;
            let is_bare = TypeCheckCtx::bare_int_literal_value(exit).is_some();
            bare_only &= is_bare;
            let answer = if is_bare {
                // A bare literal is judged as written, its own door and contract.
                self.assignable_direct(exit, expected, expr_gs, exp_gs, scope)
            } else {
                const_compat(value, &target)
            };
            match answer {
                Compat::Ok => {}
                // An unjudged bare literal leaves the loop to its literal door.
                Compat::Unknown if is_bare => return None,
                Compat::Unknown => {}
                // A proven refusal is returned at once: it outranks every later exit.
                refused => return Some(refused),
            }
        }
        // A loop of bare literals alone keeps that door (`literal_tails`).
        if bare_only {
            return None;
        }
        Some(Compat::Ok)
    }

    /// The refusal an exit chain provably gets at `expected`, or `None` when
    /// nothing in it is refused. Walked: the exit itself (a bare literal or an
    /// exact constant against the position), a constructor payload against the
    /// element type, an `if`/`match`/block value through its tails, a nested loop
    /// through its exits. Only a proven refusal is returned: a value the position
    /// cannot hold, or a payload the element type cannot hold.
    pub(super) fn exit_refusal(
        &self,
        exit: &Expr,
        expected: &TypeRef,
        expr_gs: &GenericScope,
        exp_gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
    ) -> Option<Compat> {
        let mut refused = None;
        self.judge_value_chain(exit, expected, expr_gs, exp_gs, scope, &mut refused);
        refused
    }

    fn judge_value_chain(
        &self,
        e: &Expr,
        expected: &TypeRef,
        expr_gs: &GenericScope,
        exp_gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
        refused: &mut Option<Compat>,
    ) {
        if refused.is_some() {
            return;
        }
        if TypeCheckCtx::bare_int_literal_value(e).is_some() {
            if let c @ Compat::OutOfRange { .. } =
                self.assignable_direct(e, expected, expr_gs, exp_gs, scope)
            {
                *refused = Some(c);
            }
            return;
        }
        if let Some(value) = exit_value(e) {
            if let c @ Compat::OutOfRange { .. } =
                const_compat(value, &ResolvedType::from_type_ref(expected))
            {
                *refused = Some(c);
            }
            return;
        }
        match &e.kind {
            ExprKind::If { then, else_, .. } | ExprKind::IfLet { then, else_, .. } => {
                self.judge_block_chain(then, expected, expr_gs, exp_gs, scope, refused);
                match else_ {
                    Some(ElseBranch::Block(b)) => {
                        self.judge_block_chain(b, expected, expr_gs, exp_gs, scope, refused)
                    }
                    Some(ElseBranch::If(x)) => {
                        self.judge_value_chain(x, expected, expr_gs, exp_gs, scope, refused)
                    }
                    None => {}
                }
            }
            ExprKind::Match { arms, .. } => {
                for arm in arms {
                    match &arm.body {
                        MatchArmBody::Expr(x) => {
                            self.judge_value_chain(x, expected, expr_gs, exp_gs, scope, refused)
                        }
                        MatchArmBody::Block(b) => {
                            self.judge_block_chain(b, expected, expr_gs, exp_gs, scope, refused)
                        }
                    }
                }
            }
            ExprKind::Block(b) => {
                self.judge_block_chain(b, expected, expr_gs, exp_gs, scope, refused);
            }
            ExprKind::Loop { body, .. } => {
                body.any_loop_break(|exit| {
                    if let Some(exit) = exit {
                        self.judge_value_chain(exit, expected, expr_gs, exp_gs, scope, refused);
                    }
                    refused.is_some()
                });
            }
            ExprKind::Call { func, args, .. } if args.len() == 1 => {
                if let ExprKind::Ident(ctor) = &func.kind {
                    if let Some(elem) = ctor_payload_expected(ctor, expected) {
                        self.judge_value_chain(args[0].expr(), elem, expr_gs, exp_gs, scope, refused);
                    }
                }
            }
            _ => {}
        }
    }

    fn judge_block_chain(
        &self,
        b: &Block,
        expected: &TypeRef,
        expr_gs: &GenericScope,
        exp_gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
        refused: &mut Option<Compat>,
    ) {
        if let Some(t) = &b.trailing {
            self.judge_value_chain(t, expected, expr_gs, exp_gs, scope, refused);
        }
    }

    /// Record the exact value of a computed constant that was just judged to fit
    /// `expected` at this position, for the emitter to materialize. Only a computed
    /// constant is recorded (a bare literal keeps its own emission) and only where
    /// the value fits the position's integer type.
    pub(super) fn record_proven_const(&self, value: &Expr, expected: &TypeRef) {
        if !is_computed_exit(value) || !value.id.is_set() {
            return;
        }
        let Some(n) = const_int_value(value) else { return };
        if const_fits(n, &ResolvedType::from_type_ref(expected)) {
            self.proven_const_values_buf.borrow_mut().insert(value.id, n);
        }
    }
}

/// The valued exits of a loop, in lexical order: `None` when the loop has no
/// valued exit or mixes in a bare `break` (`E_LOOP_BREAK_MIXED` names that one).
fn valued_exits(body: &Block) -> Option<Vec<&Expr>> {
    let mut exits: Vec<&Expr> = Vec::new();
    let mut bare = false;
    body.any_loop_break(|exit| {
        match exit {
            Some(v) => {
                exits.push(v);
                false
            }
            None => {
                bare = true;
                true
            }
        }
    });
    (!bare && !exits.is_empty()).then_some(exits)
}

/// Does a constructor payload take the element type it is written against? Yes
/// when it is a value with no type of its own that fits (a bare literal, a
/// constant integer expression), or when the checker gave it exactly that type.
/// A payload the checker has not typed is not refused here: nothing unproven is
/// a narrowing, and the caller's own judgement decides such a payload.
pub(super) fn payload_takes_elem(ctx: &TypeCheckCtx, payload: &Expr, elem: &TypeRef) -> bool {
    let elem_rt = ResolvedType::from_type_ref(elem);
    if exit_value(payload).is_some_and(|n| TypeCheckCtx::literal_fits_scalar(n, &elem_rt)) {
        return true;
    }
    match ctx.resolved_types_buf.borrow().get(&payload.id) {
        Some(found) => *found == elem_rt || *found == ResolvedType::Never,
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(n: i64) -> Expr {
        Expr::new(ExprKind::IntLit(n), Span::dummy())
    }

    fn bin(op: BinOp, l: i64, r: i64) -> Expr {
        Expr::new(
            ExprKind::Binary { op, left: Box::new(lit(l)), right: Box::new(lit(r)) },
            Span::dummy(),
        )
    }

    /// `18446744073709551615` as the lexer stores it: bit 63 set, negative in `i64`.
    const U64_MAX_STORED: i64 = -1;

    #[test]
    fn exact_value_reads_a_wide_lexeme_as_written() {
        assert_eq!(const_int_value(&bin(BinOp::Sub, U64_MAX_STORED, 1)), Some(18446744073709551614));
        assert_eq!(const_int_value(&bin(BinOp::Add, U64_MAX_STORED, 1)), Some(18446744073709551616));
        assert_eq!(const_int_value(&bin(BinOp::Div, U64_MAX_STORED, 2)), Some(9223372036854775807));
        assert_eq!(const_int_value(&bin(BinOp::Add, i64::MAX, 1)), Some(9223372036854775808));
        assert_eq!(const_int_value(&bin(BinOp::Sub, 0, 1)), Some(-1));
        assert_eq!(const_int_value(&bin(BinOp::Div, 1, 0)), None);
        assert_eq!(const_int_value(&bin(BinOp::Shl, 1, 64)), None);
        // (2^63 - 1)^2 fits in i128. The square of the largest u64 does not.
        assert_eq!(
            const_int_value(&bin(BinOp::Mul, i64::MAX, i64::MAX)),
            Some((1_i128 << 126) - (1_i128 << 64) + 1),
        );
        assert_eq!(const_int_value(&bin(BinOp::Mul, U64_MAX_STORED, U64_MAX_STORED)), None);
    }

    #[test]
    fn exact_value_loses_no_bits_in_a_shift() {
        // 2^62 << 1 is 2^63: exact, above every `int` and inside `u64`.
        assert_eq!(const_int_value(&bin(BinOp::Shl, 4611686018427387904, 1)), Some(9223372036854775808));
        assert_eq!(const_int_value(&bin(BinOp::Shr, 4611686018427387904, 1)), Some(2305843009213693952));
        let product = |n: i64| {
            Expr::new(
                ExprKind::Binary {
                    op: BinOp::Mul,
                    left: Box::new(bin(BinOp::Shl, 1, n)),
                    right: Box::new(bin(BinOp::Shl, 1, n)),
                },
                Span::dummy(),
            )
        };
        // A product of shifts with exact result 2^124: proven, exact.
        assert_eq!(const_int_value(&product(62)), Some(1_i128 << 124));
        // 2^126 still fits `i128`; one bit further nothing is proven.
        assert_eq!(const_int_value(&product(63)), Some(1_i128 << 126));
        assert_eq!(const_int_value(&product(64)), None);
        // The shift itself loses no bit: 2^126 is the last power of two that
        // fits, and 3 * 2^126 is not the negative number a bare shift-count
        // check would hand back.
        let shifted = |l: i64, n: i64| {
            Expr::new(
                ExprKind::Binary {
                    op: BinOp::Shl,
                    left: Box::new(bin(BinOp::Shl, l, 63)),
                    right: Box::new(lit(n)),
                },
                Span::dummy(),
            )
        };
        assert_eq!(const_int_value(&shifted(1, 63)), Some(1_i128 << 126));
        assert_eq!(const_int_value(&shifted(3, 63)), None);
        assert_eq!(const_int_value(&shifted(5, 63)), None);
    }

    #[test]
    fn exact_value_shifts_a_negative_operand_as_the_emitter_does() {
        let neg = |n: i64| {
            Expr::new(
                ExprKind::Unary { op: UnOp::Neg, operand: Box::new(lit(n)) },
                Span::dummy(),
            )
        };
        let shr = |l: Expr, r: i64| {
            Expr::new(
                ExprKind::Binary { op: BinOp::Shr, left: Box::new(l), right: Box::new(lit(r)) },
                Span::dummy(),
            )
        };
        // Arithmetic: the sign fills, this is not a division (which gives -3).
        assert_eq!(const_int_value(&shr(neg(7), 1)), Some(-4));
        assert_eq!(const_int_value(&shr(neg(1), 63)), Some(-1));
        assert_eq!(const_int_value(&shr(neg(8), 2)), Some(-2));
        // A count an `int` operand is not defined for: no value.
        assert_eq!(const_int_value(&shr(neg(7), 64)), None);
        assert_eq!(const_int_value(&shr(lit(7), 64)), None);
        // The sign of a negative constant is its own node: a stored negative
        // literal is a wide lexeme and stays the `u64` it names.
        assert_eq!(const_int_value(&shr(lit(U64_MAX_STORED), 1)), Some(9223372036854775807));
    }

    #[test]
    fn exact_value_bounds_follow_the_written_type() {
        let ty = |n: &str| ResolvedType::from_type_ref(&prim_ref(n, Span::dummy()));
        let (u64_ty, u8_ty, int_ty, uint_ty) = (ty("u64"), ty("u8"), ty("int"), ty("uint"));
        assert!(const_fits(18446744073709551615, &u64_ty));
        assert!(const_fits(9223372036854775808, &u64_ty));
        assert!(!const_fits(18446744073709551616, &u64_ty));
        assert!(!const_fits(-1, &u64_ty));
        assert!(!const_fits(-1, &uint_ty));
        assert!(!const_fits(9223372036854775808, &int_ty));
        assert!(!const_fits(256, &u8_ty));
        assert!(const_range_check(256, &u8_ty).unwrap().contains("256 > u8.MAX"));
    }
}
