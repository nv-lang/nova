// SPDX-License-Identifier: MIT OR Apache-2.0
// clang -DNOVA_USE_LIBUV -iquote compiler-codegen/nova_rt spec_tests/conformance/standalone/r2159_wait_reason.c -luv -o probe
#ifdef NDEBUG
#error This test requires assertions
#endif
#include "nova_rt.h"
#include <assert.h>

// A single worker and a real fail frame. Compare the opaque reason itself:
// CancelToken[T] need not carry a string.
#ifdef _MSC_VER
#define PROBE_TLS __declspec(thread)
#else
#define PROBE_TLS __thread
#endif
PROBE_TLS NovaFiberQueue* _nova_active_scope_tls;
PROBE_TLS int _nova_active_slot_tls;
PROBE_TLS NovaFailFrame* _nova_fail_top_tls;
PROBE_TLS NovaFiberErrorState _nova_error_state_native;
PROBE_TLS NovaFiberErrorState* _nova_error_state_p_tls;
#undef PROBE_TLS
void* nova_alloc(size_t n) { return calloc(1, n); }
void _nova_cancel_no_handler(void) { abort(); }
static mco_coro fiber;
static NovaSpawnCtxBase base;
mco_coro* mco_running(void) { return &fiber; }
void* mco_get_user_data(mco_coro* co) { assert(co == &fiber); return &base; }

static NovaFiberQueue owner, first, second;
static NovaFailFrame frame;

static void expect_cancel(void* reason) {
    _nova_fail_top = &frame;
    if (setjmp(frame.jmp) == 0) {
        nova_sched_wait_cancelled(nova_sched_fiber_cancelled_scope());
        abort();
    }
    _nova_fail_top = NULL;
    assert(frame.error_kind == NOVA_THROW_CANCEL);
    assert(frame.error_reason_ptr == reason);
}

int main(void) {
    int a = 1, b = 2;
    _nova_active_scope = &owner;
    _nova_active_slot = 3;
    first.owner_scope = second.owner_scope = &owner;
    first.owner_slot = second.owner_slot = 3;
    first.cancel_reason_ptr = &a;
    second.cancel_reason_ptr = &b;
    nova_abool_store(&first.cancel_requested, true);
    nova_abool_store(&second.cancel_requested, true);
    nova_scope_arm_pre_cancel(&first);
    nova_scope_arm_pre_cancel(&first);
    nova_scope_arm_pre_cancel(&second);
    expect_cancel(&a);
    nova_scope_release_pre_cancel(&first);
    expect_cancel(&b);
    nova_scope_release_pre_cancel(&second);
    assert(!nova_sched_pre_cancelled(&owner, 3));
    assert(!nova_sched_wait_reason(NULL));
    base._nova_parent_scope = &first;
    expect_cancel(&a);
    free(owner.pre_cancels);
    puts("owner and child preserve cancellation reasons");
}
