//! D414, variant B (registry 221.1, X5c): the whole body of a `supervised`
//! block, its trailing expression included, runs BEFORE the join. A resource
//! the trailing makes therefore exists before the scope's outcome is known.
//! When the scope then expires, the value is not yielded ("it is cancelled
//! together with the scope") -- and the resource is released by the scope
//! itself, through the same consume entry a bare `consume X = e;` runs at its
//! owner's FAIL run-site: `emit_consume_entry_cleanup` (shield, watchdog,
//! exactly-once counter, the cleanup's own fail-frame, composition of a
//! failing cleanup into the suppressed chain).

use super::{CEmitter, ConsumePolicy, ConsumeTail, DeferOutcome};

impl CEmitter {
    /// Release the resource held by a `supervised` result variable `rv` (C
    /// type `c_ty`, type name `type_name`) because the scope ended the way
    /// `frame` records. `ready` is the flag set once the tail was stored: a
    /// body that failed earlier made nothing, and the result variable is a
    /// zero cell. `id` names the shield and counter locals declared next to
    /// the scope's landing frame (`emit_supervised`).
    pub(super) fn emit_supervised_result_release(
        &mut self,
        type_name: &str,
        c_ty: &str,
        rv: &str,
        ready: &str,
        frame: &str,
        id: usize,
    ) {
        self.line(&format!("if ({}) {{", ready));
        self.indent += 1;
        self.line(&format!("{} = 0;", ready));
        let chain = self.fresh_tmp();
        self.line(&format!("NovaErrorChain* {} = {}.error_suppressed;", chain, frame));
        let c_binding = if c_ty.starts_with("NovaValue_") && !c_ty.ends_with('*') {
            // Read the volatile slot before passing the discarded value to the
            // ordinary by-address cleanup ABI.
            let value = self.fresh_tmp();
            self.line(&format!("{c_ty} {value} = {rv};"));
            format!("(&{value})")
        } else {
            rv.to_string()
        };
        let policy = ConsumePolicy {
            volatile_value_type: None,
            type_name: type_name.to_string(),
            c_binding,
            prev_deadline_var: format!("_nova_sup_prevdl_{}", id),
            has_resource_trace: self.effect_schemas.contains_key("ResourceTrace"),
            count_var: format!("_nova_sup_ccount_{}", id),
            // Same as the bare auto-cleanup binding: the shield is there,
            // the watchdog threshold is not wired ("0" disarms it).
            threshold_var: "0".to_string(),
            nova_binding: None,
            re_consume: false,
        };
        let df = self.fresh_tmp();
        self.emit_consume_entry_cleanup(
            &policy,
            DeferOutcome::FromFrame(frame),
            &df,
            ConsumeTail::FailChain { failframe: frame.to_string(), chain: chain.clone() },
        );
        self.line(&format!("{}.error_suppressed = {};", frame, chain));
        self.indent -= 1;
        self.line("}");
    }
}
