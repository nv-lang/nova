//! Registry 221.1 #2148: a spread's source is evaluated once, into a local.
//!
//! `[item(1), ...src(), item(9)]` printed `spread` five times for a source of
//! two elements (2n+1: once for the length, twice per element). An operand is
//! emitted into a C expression STRING, and the two array-literal lowerings
//! pasted that string into the `while` header -- `src()->len`, `src()->data[i]`
//! -- so the C re-ran the call at every read of it. A source that is a place
//! hid it (a read has no effect); a call repeated its effects, silently.
//!
//! D60 builds the literal from an EXISTING value (`...src` inserts the elements
//! of a value, 03-syntax "Spread `...x` в литералах"), left to right -- the
//! source is one element of the literal and is evaluated once, where it is
//! written. The same door as #1627's `hoist_operand`: the source is emitted at
//! its position into a temporary of its own C type, and the loop reads the
//! name. Carina places a spread's source in a local the same way
//! (`emit_literals.nv`, `_novac_tmp_s`).

use crate::ast::Expr;

impl super::CEmitter {
    /// #2148: evaluate the spread source `expr` now, once, and return the C
    /// name that stands for it. The caller reads the name as many times as
    /// its lowering needs; a read of a local has no effect.
    pub(super) fn spread_source(&mut self, expr: &Expr) -> Result<String, String> {
        let c = self.emit_expr(expr)?;
        let ty = self.infer_expr_c_type(expr);
        if ty.trim().is_empty() || ty.trim() == "void" {
            // Fail loud: without a type the source cannot be saved, and
            // returning the expression would paste a call into the loop again.
            return Err(format!(
                "internal: #2148 spread source -- the C type of a spread's source is \
                 unknown (`{}`), so it cannot be evaluated once",
                ty
            ));
        }
        let tmp = self.fresh_tmp();
        self.line(&format!("{} {} = {};", ty, tmp, c));
        self.var_types.insert(tmp.clone(), ty);
        Ok(tmp)
    }
}
