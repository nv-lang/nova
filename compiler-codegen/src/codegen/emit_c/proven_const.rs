//! №2593 (D485 §3, D489): emit-side integration of the proven-constant channel
//! (`ModuleEnv.proven_const_values`): the setter, the lookup and the literal a
//! proven value is emitted as. A child module of `codegen::emit_c` per the
//! arch-ratchet's rule (the `variant_ctor_channel.rs` precedent): what stays in
//! `emit_c.rs` is the struct field + init, the `mod` line and the two consult
//! sites (`emit_expr_with_target_type`, the valued `break`).
//!
//! A computed integer constant (`300 - 45`, `18446744073709551615 / 2`) at a
//! position with a type is judged by the checker through its exact value. The
//! emitter must not compute it again from operands re-typed to the target:
//! `300 - 45` into `u8` became a run-time overflow panic for a value the checker
//! had just proven to be 255, and a wide one a wrong number (`-1 / 2` in `i64`).
//! The checker records each value it proved to fit its position
//! (`TypeCheckCtx::record_proven_const`); the emitter writes exactly that value,
//! as a decimal literal of the target's C type. An expression absent from the
//! channel is emitted exactly as before.

use super::CEmitter;

/// A proven exact constant value as a literal of the sized-integer C type
/// `ty_c`, when the value is in that type's range. Written as the decimal it
/// is -- no cast through `i64`: the upper half of `u64` keeps its bits on every
/// platform. `None` for a value out of range and for a C type that is not one
/// of these (the caller emits as before).
fn const_value_literal(value: i128, ty_c: &str) -> Option<String> {
    // The range is the written type's own: a value that fits `uint32_t` does
    // not thereby fit `uint8_t`.
    let (lo, hi, suffix) = match ty_c {
        "int8_t" => (i128::from(i8::MIN), i128::from(i8::MAX), ""),
        "int16_t" => (i128::from(i16::MIN), i128::from(i16::MAX), ""),
        "int32_t" => (i128::from(i32::MIN), i128::from(i32::MAX), ""),
        "uint8_t" | "nova_byte" => (0, i128::from(u8::MAX), "U"),
        "uint16_t" => (0, i128::from(u16::MAX), "U"),
        "uint32_t" | "nova_char" => (0, i128::from(u32::MAX), "U"),
        "uint64_t" | "nova_uint" => (0, i128::from(u64::MAX), "ULL"),
        // The wide signed types: `i64` is `int64_t` where a type is named and
        // `nova_int` where a value is, `int` is `nova_int`.
        "int64_t" | "nova_int" => return wide_signed_literal(value, ty_c),
        _ => return None,
    };
    // A cast of a literal of its own type: the suffix belongs to the value.
    (lo..=hi).contains(&value).then(|| format!("(({ty_c}){value}{suffix})"))
}

/// A proven value of a 64-bit signed type as its literal. Every value up to
/// `i64::MAX` is a decimal that is already signed in C. `INT64_MIN` is not:
/// `-9223372036854775808` negates a lexeme C reads as unsigned, so it is written
/// as `INT64_MIN + 1` minus one, both exact. `None` outside the type.
fn wide_signed_literal(value: i128, ty_c: &str) -> Option<String> {
    if value == i128::from(i64::MIN) {
        return Some(format!("(({})(-9223372036854775807 - 1))", ty_c));
    }
    (i128::from(i64::MIN)..=i128::from(i64::MAX))
        .contains(&value)
        .then(|| format!("(({ty_c}){value})"))
}

impl CEmitter {
    /// Feed the proven-constant channel the checker populated.
    pub fn set_proven_const_values(
        &mut self,
        m: &std::collections::HashMap<crate::ast::ExprId, i128>,
    ) {
        self.proven_const_values = m.clone();
    }

    /// The literal `expr` is emitted as when the checker proved its exact value
    /// to fit the sized-integer C type `target_ty_c`; `None` when the channel
    /// has no such value or it is not representable in that type.
    pub(super) fn proven_const_literal(
        &self,
        id: crate::ast::ExprId,
        target_ty_c: &str,
    ) -> Option<String> {
        self.proven_const_values
            .get(&id)
            .and_then(|value| const_value_literal(*value, target_ty_c))
    }
}

impl CEmitter {
    /// A call argument may have no C target yet. For a proven integer
    /// payload, read the Option instance that the checker assigned to the
    /// constructor. Re-inferring the arithmetic expression alone loses i64.
    pub(super) fn proven_option_payload(
        &self,
        call_id: crate::ast::ExprId,
        payload: crate::ast::ExprId,
    ) -> Option<(&'static str, String)> {
        let value = *self.proven_const_values.get(&payload)?;
        let crate::types::ResolvedType::Named { name, args, .. } =
            self.resolved_types.get(&call_id)? else { return None };
        if name != "Option" || args.len() != 1 {
            return None;
        }
        let ty = Self::primitive_name_to_c(args[0].int_name()?)?;
        Some((ty, const_value_literal(value, ty)?))
    }

    /// Context-free emission of a signed value already proven by the checker.
    pub(super) fn proven_int_const_literal(&self, expr: &crate::ast::Expr) -> Option<String> {
        let value = *self.proven_const_values.get(&expr.id)?;
        let ty = self.resolved_types.get(&expr.id)?;
        match ty.int_name()? {
            "int" => const_value_literal(value, "nova_int"),
            "i64" => const_value_literal(value, "int64_t"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::const_value_literal;

    #[test]
    fn a_literal_keeps_the_range_of_its_own_type() {
        // `uint8_t` and `uint16_t` are not `uint32_t`: 256 is inside the last
        // and outside the first, 65536 outside the second.
        assert_eq!(const_value_literal(255, "uint8_t").as_deref(), Some("((uint8_t)255U)"));
        assert_eq!(const_value_literal(255, "nova_byte").as_deref(), Some("((nova_byte)255U)"));
        assert_eq!(const_value_literal(256, "uint8_t"), None);
        assert_eq!(const_value_literal(256, "nova_byte"), None);
        assert_eq!(const_value_literal(65535, "uint16_t").as_deref(), Some("((uint16_t)65535U)"));
        assert_eq!(const_value_literal(65536, "uint16_t"), None);
        assert_eq!(const_value_literal(65536, "uint32_t").as_deref(), Some("((uint32_t)65536U)"));
        assert_eq!(const_value_literal(4294967295, "uint32_t").as_deref(), Some("((uint32_t)4294967295U)"));
        assert_eq!(const_value_literal(-1, "uint8_t"), None);
        assert_eq!(const_value_literal(-1, "uint32_t"), None);
    }

    #[test]
    fn a_literal_is_the_exact_value_not_its_i64_bits() {
        // The upper half of `u64` keeps its bits: no cast through `i64`.
        assert_eq!(
            const_value_literal(18446744073709551614, "uint64_t").as_deref(),
            Some("((uint64_t)18446744073709551614ULL)")
        );
        assert_eq!(
            const_value_literal(9223372036854775808, "uint64_t").as_deref(),
            Some("((uint64_t)9223372036854775808ULL)")
        );
        assert_eq!(const_value_literal(1, "nova_uint").as_deref(), Some("((nova_uint)1ULL)"));
        assert_eq!(const_value_literal(18446744073709551616, "uint64_t"), None);
        // The smallest signed values are a positive lexeme negated, then cast.
        assert_eq!(const_value_literal(-128, "int8_t").as_deref(), Some("((int8_t)-128)"));
        assert_eq!(const_value_literal(127, "int8_t").as_deref(), Some("((int8_t)127)"));
        assert_eq!(const_value_literal(-129, "int8_t"), None);
        assert_eq!(const_value_literal(128, "int8_t"), None);
        assert_eq!(const_value_literal(-32768, "int16_t").as_deref(), Some("((int16_t)-32768)"));
        assert_eq!(const_value_literal(-2147483648, "int32_t").as_deref(), Some("((int32_t)-2147483648)"));
        assert_eq!(const_value_literal(2147483648, "int32_t"), None);
    }

    #[test]
    fn a_wide_signed_value_is_its_literal_and_the_minimum_is_exact() {
        for ty in ["int64_t", "nova_int"] {
            assert_eq!(
                const_value_literal(9223372036854775807, ty),
                Some(format!("(({ty})9223372036854775807)"))
            );
            assert_eq!(const_value_literal(0, ty), Some(format!("(({ty})0)")));
            assert_eq!(const_value_literal(-1, ty), Some(format!("(({ty})-1)")));
            assert_eq!(
                const_value_literal(-9223372036854775807, ty),
                Some(format!("(({ty})-9223372036854775807)"))
            );
            // Not `-9223372036854775808`: C reads that lexeme as unsigned.
            assert_eq!(
                const_value_literal(-9223372036854775808, ty),
                Some(format!("(({ty})(-9223372036854775807 - 1))"))
            );
            assert_eq!(const_value_literal(9223372036854775808, ty), None);
            assert_eq!(const_value_literal(-9223372036854775809, ty), None);
        }
        // Types this channel does not write keep the emission they have.
        for ty in ["size_t", "intptr_t", ""] {
            assert_eq!(const_value_literal(5, ty), None, "{ty}");
        }
    }
}
