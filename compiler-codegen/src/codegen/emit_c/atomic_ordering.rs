//! Non-escaping ordering literals passed to the runtime's AtomicInt load/store.

use super::MethodSig;

pub(super) fn borrow_literal(sig: &MethodSig, args: &mut [String]) {
    if !sig.is_external
        || !matches!(
            sig.c_name.as_str(),
            "Nova_AtomicInt_method_load_MemOrdering" | "Nova_AtomicInt_method_store_MemOrdering"
        )
    {
        return;
    }
    let Some(order) = args.last_mut() else { return };
    // These runtime functions synchronously read the tag and never keep
    // the pointer. The compound literal has the lifetime of the C block.
    let ctor = order.strip_prefix("(nova_int)(intptr_t)").unwrap_or(order);
    let variant = match ctor.strip_prefix("nova_make_MemOrdering_")
        .and_then(|ctor| ctor.strip_suffix("()"))
    {
        Some(variant @ ("Relaxed" | "Acquire" | "Release" | "AcqRel" | "SeqCst")) => variant,
        _ => return,
    };
    *order = format!("&(Nova_MemOrdering){{.tag = NOVA_TAG_MemOrdering_{variant}}}");
}
