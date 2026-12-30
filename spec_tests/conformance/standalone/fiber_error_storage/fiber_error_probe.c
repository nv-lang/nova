// SPDX-License-Identifier: MIT OR Apache-2.0
#include "../../../../compiler-codegen/nova_rt/nova_rt.h"

typedef struct ErrorProbe {
    NovaFiberQueue queue;
    NovaChildError children[4];
    bool independent_storage;
} ErrorProbe;

static void report_from_child_stack(mco_coro* co) {
    ErrorProbe* probe = (ErrorProbe*)mco_get_user_data(co);
    char backing[] = "prefix-tail";
    NovaSpawnCtxBase base = {0};
    base._nova_parent_scope = &probe->queue;

    nova_str prefix = nova_str_of(backing, 6);
    nova_fiber_report_atomic_str(&probe->queue, prefix, NOVA_THROW_USER,
                                 NULL, NULL, NOVA_TID_NONE);
    for (int i = 0; i < 4; i++) {
        base._nova_parent_slot = i;
        nova_str view = i == 2 ? nova_str_of(backing, 3) : prefix;
        if (i == 3) backing[0] = 'P';
        nova_fiber_report_child_str(&base, view, NOVA_THROW_USER,
                                    NULL, NULL, NOVA_TID_NONE, NULL);
    }
    probe->independent_storage = nova_child_error_message(&probe->children[0]).ptr != prefix.ptr;
}

nova_int fiber_error_storage_probe(void) {
    ErrorProbe probe = {0};
    nova_scope_init(&probe.queue);
    if (nova_main_drain_error(&probe.queue) != NULL) return 1;
    NovaFiberQueue cancelled = {0};
    nova_scope_init(&cancelled);
    nova_fiber_report_atomic_kinded(&cancelled, "cancelled", NOVA_THROW_CANCEL,
                                    NULL, NULL, NOVA_TID_NONE);
    if (nova_main_drain_error(&cancelled) != NULL) return 2;

    NovaFiberQueue sliced = {0};
    nova_scope_init(&sliced);
    const char original[] = "prefix-tail";
    nova_fiber_report_atomic_str(&sliced, nova_str_of(original, 6), NOVA_THROW_USER,
                                 NULL, NULL, NOVA_TID_NONE);
    const char* c_slice = nova_main_drain_error(&sliced);
    if (!c_slice || strcmp(c_slice, "prefix") != 0) return 10;

    probe.queue.has_supervisor = true;
    probe.queue.child_error = probe.children;
    probe.queue.child_capacity = 4;
    mco_desc desc = mco_desc_init(report_from_child_stack, 0);
    desc.user_data = &probe;
    mco_coro* co = NULL;
    if (mco_create(&co, &desc) != MCO_SUCCESS) return 3;
    mco_result resumed = mco_resume(co);
    mco_destroy(co);
    if (resumed != MCO_SUCCESS) return 4;

    const char* c_message = nova_main_drain_error(&probe.queue);
    if (!c_message || strcmp(c_message, "prefix") != 0) return 5;
    nova_str message = nova_main_drain_error_str(&probe.queue);
    if (!probe.independent_storage || message.len != 6
        || memcmp(message.ptr, "prefix", 6) != 0) return 6;

    NovaFailFrame frame = {0};
    for (int i = 0; i < 4; i++) {
        const NovaChildError* child = &probe.children[i];
        nv_compose_suppressed_identified(&frame, nova_child_error_message(child),
            nova_fiber_error_identity(child->msg, child->message),
            child->kind, child->payload, child->tid);
    }
    NovaErrorChain* node = frame.error_suppressed;
    if (!node || node->msg.len != 6 || memcmp(node->msg.ptr, "Prefix", 6) != 0) return 7;
    node = node->next;
    if (!node || node->msg.len != 3 || memcmp(node->msg.ptr, "pre", 3) != 0) return 8;
    node = node->next;
    if (!node || node->msg.len != 6 || memcmp(node->msg.ptr, "prefix", 6) != 0 || node->next) return 9;
    return 0;
}
