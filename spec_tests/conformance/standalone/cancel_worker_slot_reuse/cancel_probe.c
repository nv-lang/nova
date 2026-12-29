// SPDX-License-Identifier: MIT OR Apache-2.0
#include "../../../../compiler-codegen/nova_rt/nova_rt.h"

typedef struct CancelProbe {
    NovaFiberQueue worker;
    mco_coro* replacement;
    mco_coro* expected_wake;
    int stops;
    int foreign_stops;
    int wakes;
    bool valid;
} CancelProbe;

static void never_run(mco_coro* co) {
    (void)co;
    abort();
}

static NovaStopMode foreign_stop(void* handle) {
    CancelProbe* probe = (CancelProbe*)handle;
    probe->foreign_stops++;
    return NOVA_STOP_SYNC;
}

static NovaStopMode replace_second_slot(void* handle) {
    CancelProbe* probe = (CancelProbe*)handle;
    NovaFiberQueue* scope = &probe->worker;
    NovaSchedState* sched = nova_sched_find_state(scope);
    probe->stops++;
    if (nova_aint_load(&scope->slot_lock) ||
        nova_aint_load(&nova_sched_pending_stop_at(sched, 0)->users) != 1) {
        probe->valid = false;
        return NOVA_STOP_SYNC;
    }

    /* The first stop hands control to the slot owner before the walk
     * reaches slot 1. Leave the old coroutine allocated so a cached co
     * deterministically matches the old parent and calls the wrong stop
     * function instead of relying on a use-after-free to trap. */
    nova_scope_free_slot(scope, 1);
    nova_sched_lock_word(&scope->slot_lock);
    scope->fibers[1] = probe->replacement;
    __atomic_store_n(&scope->slot_lock, 0, __ATOMIC_RELEASE);
    nova_sched_register_pending(scope, 1, probe, foreign_stop);
    return NOVA_STOP_SYNC;
}

static void record_dispatch(void* context, mco_coro* co) {
    CancelProbe* probe = (CancelProbe*)context;
    probe->wakes++;
    if (co != probe->expected_wake || nova_aint_load(&probe->worker.slot_lock))
        probe->valid = false;
}

nova_int cancel_worker_slot_reuse_probe(void) {
    NovaFiberQueue parent = {0};
    NovaFiberQueue foreign_parent = {0};
    CancelProbe probe = {0};
    NovaFiberQueue* scope = &probe.worker;
    nova_scope_init(scope);
    probe.valid = true;
    scope->dispatch_ready = record_dispatch;
    scope->dispatch_ctx = &probe;

    NovaSpawnCtxBase bases[4] = {0};
    mco_coro* fibers[4] = {0};
    for (int i = 0; i < 4; i++) {
        bases[i]._nova_parent_scope = i == 3 ? &foreign_parent : &parent;
        bases[i]._nova_fiber_scope = scope;
        bases[i]._nova_worker_slot = i == 3 ? 1 : i;
        mco_desc desc = _NOVA_MCO_DESC_INIT(never_run);
        desc.user_data = &bases[i];
        if (mco_create(&fibers[i], &desc) != MCO_SUCCESS) abort();
    }
    nova_scope_grow(scope, 3);
    for (int i = 0; i < 3; i++) scope->fibers[i] = fibers[i];
    __atomic_store_n(&scope->count, 3, __ATOMIC_RELEASE);
    probe.replacement = fibers[3];
    probe.expected_wake = fibers[2];

    nova_sched_register_pending(scope, 0, &probe, replace_second_slot);
    NovaSchedState* sched = nova_sched_find_state(scope);
    nova_aint_store(&bases[2]._nova_park_state, NOVA_PARK_DESC);
    __atomic_store_n(nova_sched_parked_co_at(sched, 2), fibers[2], __ATOMIC_RELEASE);

    nova_sched_cancel_worker_slots(scope, &parent);
    bool ok = probe.valid && probe.stops == 1 && probe.foreign_stops == 0 &&
              probe.wakes == 1 && nova_aint_load(&nova_sched_pending_stop_at(sched, 0)->users) == 0;
    nova_sched_unregister_pending(scope, 0);
    nova_sched_unregister_pending(scope, 1);
    for (int i = 0; i < 4; i++) mco_destroy(fibers[i]);
    return ok;
}

typedef struct StopDrainProbe {
    NovaFiberQueue* scope;
    NovaFiberQueue* parent;
    NovaPendingStop* pending;
    int slot;
    mco_coro* waiter;
    nova_atomic_int progress;
} StopDrainProbe;

static StopDrainProbe* active_drain;

static nova_bool drain_started(void* handle) {
    return nova_aint_load(&((StopDrainProbe*)handle)->progress) != 0;
}

static void drain_probe_yield(void) {
    if (mco_running()) nova_fiber_yield();
    else uv_sleep(0); /* native test canceller only */
}

static NovaStopMode drain_stop(void* handle) {
    StopDrainProbe* probe = (StopDrainProbe*)handle;
    nova_aint_store(&probe->progress, 1);
    nova_goready(probe->waiter);

    /* A sole worker must be able to run the retiring fiber and let us
     * resume after it parks. The callback still owns a stack handle. */
    while (__atomic_load_n(&probe->pending->callback, __ATOMIC_ACQUIRE) ||
           nova_park_state_load(probe->waiter) != NOVA_PARK_DESC)
        drain_probe_yield();

    nova_goready(probe->waiter); /* a wake that does not return the borrow */
    while (nova_park_state_load(probe->waiter) != NOVA_PARK_DESC) drain_probe_yield();

    nova_aint_store(&probe->progress, 2);
    return NOVA_STOP_SYNC;
}

nova_int cancel_stop_drain_wait(void) {
    mco_coro* co = mco_running();
    NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);
    StopDrainProbe probe = {0};
    probe.scope = _nova_active_scope;
    probe.parent = base->_nova_parent_scope;
    probe.slot = _nova_active_slot;
    probe.waiter = co;
    nova_aint_init(&probe.progress, 0);
    nova_sched_register_pending(probe.scope, probe.slot, &probe, drain_stop);
    probe.pending = nova_sched_pending_stop_at(nova_sched_find_state(probe.scope), probe.slot);
    __atomic_store_n(&active_drain, &probe, __ATOMIC_RELEASE);
    nova_sched_park_until(probe.scope, probe.slot, drain_started, &probe);
    nova_sched_unregister_pending(probe.scope, probe.slot);
    return nova_aint_load(&probe.progress) == 2;
}

static StopDrainProbe* take_drain_probe(void) {
    StopDrainProbe* probe;
    while (!(probe = __atomic_exchange_n(&active_drain, NULL, __ATOMIC_ACQ_REL)))
        nova_fiber_yield();
    return probe;
}

void cancel_stop_drain_deliver(nova_int worker_walk) {
    StopDrainProbe* probe = take_drain_probe();
    if (worker_walk)
        nova_runtime_cancel_worker_fibers(probe->parent);
    else
        nova_sched_cancel_pending_slot(probe->scope, probe->slot);
}

typedef struct NativeDrain {
    NovaFiberQueue* scope;
    nova_atomic_bool done;
} NativeDrain;

static void native_drain_deliver(void* handle) {
    NativeDrain* drain = (NativeDrain*)handle;
#ifdef NOVA_GC_BOEHM
    nova_gc_register_my_thread();
#endif
    nova_sched_cancel_all_pending(drain->scope);
#ifdef NOVA_GC_BOEHM
    nova_gc_unregister_my_thread();
#endif
    nova_abool_store(&drain->done, true);
}

void cancel_stop_drain_deliver_native(void) {
    NativeDrain drain = {0};
    drain.scope = take_drain_probe()->scope;
    nova_abool_init(&drain.done, false);
    uv_thread_t thread;
    if (uv_thread_create(&thread, native_drain_deliver, &drain)) abort();
    while (!nova_abool_load(&drain.done)) nova_fiber_yield();
    if (uv_thread_join(&thread)) abort();
}
