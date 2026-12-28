// SPDX-License-Identifier: MIT OR Apache-2.0
#include "../../../../compiler-codegen/nova_rt/nova_rt.h"

/* Only the two fibers on the fixture's sole worker access these pointers.
 * The peer holds a synthetic unsubmitted job credit until the waiter parks.
 * Rolling the credit back uses the same zero-transition path as driver ACK. */
static NovaFiberQueue* pending;
static mco_coro* waiter;
static bool returned;

nova_int ack_probe_wait(void) {
    NovaFiberQueue scope = {0};
    nova_scope_init(&scope);
    nova_aint_inc(&scope.pending_driver_jobs);
    waiter = mco_running();
    pending = &scope;
    nova_scope_drain_driver_jobs(&scope);
    returned = true;
    return nova_aint_load(&scope.pending_driver_jobs);
}

nova_int ack_probe_step(nova_int acknowledge) {
    if (returned) return -1;
    if (!pending || nova_park_state_load(waiter) != NOVA_PARK_DESC) return 0;
    if (acknowledge) {
        NovaFiberQueue* scope = pending;
        pending = NULL;
        waiter = NULL;
        nova_driver_rollback_ack(scope);
    } else {
        nova_goready(waiter);
    }
    return 1;
}

nova_int ack_probe_complete_first(void) {
    NovaFiberQueue scope = {0};
    nova_scope_init(&scope);
    nova_aint_inc(&scope.pending_driver_jobs);
    nova_driver_rollback_ack(&scope);
    nova_scope_drain_driver_jobs(&scope);
    return nova_aint_load(&scope.pending_driver_jobs);
}
