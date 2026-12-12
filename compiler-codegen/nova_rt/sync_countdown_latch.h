// SPDX-License-Identifier: MIT OR Apache-2.0
// Plan 103.4 Agent-C — CountDownLatch: one-shot count-down rendezvous.
//
// Java-style: immutable initial count, only count_down() decreases.
// await() parks fiber until count reaches 0.
// count_down() at count==0 is a no-op (saturating semantic, Java parity).
// new(count) panics unconditionally if count <= 0.
//
// Design mirrors WaitGroup waiter model:
//  - doubly-linked list of parked fibers (NovaCDLWaiter, stack-allocated)
//  - all waiters woken when count reaches 0 (WakeAll semantics)
//  - await_for: libuv timer + NovaCDLTLFHandle (malloc'd, freed in close_cb)
//
// Waiting rules (docs/dev/mn-coding-conventions.md §16, Vela rework):
//  - A waiter record carries its fiber (mco_coro*). count_down() reads the
//    pointer under cdl->mu, while the record is still linked, and wakes by it
//    (nova_goready); nothing is woken by slot. The walk, the retirement of
//    the timers and the wakes are ONE critical section (registry 221.1, walk
//    after unlock, c03a38c85): a record is never touched after the unlock.
//  - One outcome word per await (outcome): READY is written by count_down(),
//    TIMED_OUT by the timer callback, both under cdl->mu before the wake; the
//    waiter reads it after its resume, which the same lock orders. A waiter
//    that leaves by cancel unlinks its record under cdl->mu itself and throws
//    there: one wait, one outcome.
//  - A caller that is not a fiber has no coroutine to park and no pointer
//    anyone could wake: it polls with a bound (NOVA_WAIT_POLL_SPINS attempts
//    back to back, then the OS thread sleeps between attempts).
//
// GC-race fix (M:N Windows): Nova_CountDownLatch allocated via
// nova_alloc_uncollectable (same as Mutex — Plan 103.3 Discovery).
//
// Runtime invariants: ALL checked unconditionally (not NOVA_SYNC_ASSERT),
// per Plan 103.5 Discovery "unconditional-invariant" pattern.
//
// Included from sync_primitives.h (which is included from nova_rt.h).
// Prerequisite headers (included first in nova_rt.h):
//   effects.h     — Nova_Fail_fail, nova_throw, nova_str_from_cstr
//   fibers.h      — NovaFiberQueue, _nova_active_scope, _nova_active_slot
//   sched.h       — nova_sched_park_with_unlock, nova_goready
//   sync.h        — nova_park_mutex_t
//   sync_barrier.h — the wait node: NOVA_WAIT_*, _nova_wait_poll_* (included first)
//   libuv          — uv_timer_t, uv_timer_init/start, uv_close
//
// C name mangling (ExternalRegistry auto-derives from sync.nv):
//   CountDownLatch.new(count)        → Nova_CountDownLatch_static_new
//   CountDownLatch @count_down()     → Nova_CountDownLatch_method_count_down
//   CountDownLatch @count_down_n(n)  → Nova_CountDownLatch_method_count_down_n
//   CountDownLatch @await()          → Nova_CountDownLatch_method_await
//   CountDownLatch @try_await()      → Nova_CountDownLatch_method_try_await
//   CountDownLatch @await_for(t) → Nova_CountDownLatch_method_await_for
//   CountDownLatch @current_count()  → Nova_CountDownLatch_method_current_count

#ifndef NOVA_RT_SYNC_COUNTDOWN_LATCH_H
#define NOVA_RT_SYNC_COUNTDOWN_LATCH_H

#include <stdio.h>    /* fprintf — malloc-failure diagnostics */
#include <stdlib.h>   /* abort/malloc/free — NovaCDLTLFHandle (raw-malloc'd, not GC-managed) */
#include "timer_start.h"

/* ── TLF handle (await_for timer state) ─────────────────────── */

/* NovaCDLTLFHandle is raw-malloc'd (NOT GC-managed). Lifecycle:
 *   allocated in await_for() before park.
 *   timer_cb or close_cb frees it (via _nova_cdl_tlf_close_cb).
 *
 * Protocol (all under cdl->mu for serialization):
 *   - await_for(): alloc handle, enqueue timed waiter, start timer, park.
 *   - count reaches 0 (wake path): nullify handle->waiter, wake fiber.
 *     Timer fires next but sees waiter==NULL → no-op.
 *   - timer fires first: remove waiter from queue, write its outcome
 *     TIMED_OUT, nullify handle->waiter, wake the fiber by pointer, call
 *     uv_close (all under cdl->mu).
 *   - the waiter leaves by cancel: handle->waiter = NULL under cdl->mu
 *     (handoff retire); the timer fires later as a no-op.
 *   - close_cb: frees handle (raw malloc). */

typedef struct NovaCDLTLFHandle {
    uv_timer_t  timer;    /* embedded; must be first (timer.data = handle) */
    void*       cdl;      /* Nova_CountDownLatch* — void* for forward-compat */
    void*       waiter;   /* NovaCDLWaiter* or NULL when race is resolved */
} NovaCDLTLFHandle;

static void _nova_cdl_tlf_close_cb(uv_handle_t* h) {
    free(h->data);   /* free NovaCDLTLFHandle (raw malloc) */
}

/* ── CDL waiter (stack-allocated in parking fiber's frame) ─────── */

typedef struct NovaCDLWaiter {
    mco_coro*              co;          /* the waiting fiber: woken by this pointer */
    NovaFiberQueue*        scope;       /* park address (scope, slot) of the fiber */
    int                    slot;
    struct NovaCDLWaiter*  next;
    struct NovaCDLWaiter*  prev;
    int                    outcome;     /* NOVA_WAIT_*; written under cdl->mu */
    NovaCDLTLFHandle*      tlf_handle;  /* NULL for plain await() waiters */
} NovaCDLWaiter;

/* ── CountDownLatch ─────────────────────────────────────────────── */

/* One-shot count-down rendezvous.
 *
 * new(count > 0): initialize with immutable count.
 * count_down(): decrement; if reaches 0 → wake all waiters.
 * await(): park until count == 0.
 *
 * Key difference vs WaitGroup:
 *  - initial count is fixed; only count_down() (no add()).
 *  - count_down at count==0 is a no-op (saturating), never panics.
 *  - new(0) panics (must have at least one thing to count down). */
typedef struct {
    nova_park_mutex_t   mu;    /* guards count + waiter list */
    int            count; /* current count; monotonically non-increasing */
    NovaCDLWaiter* head;
    NovaCDLWaiter* tail;
    /* Test door only (registry 221.1, walk after unlock): inert unless a
     * fixture arms it. */
    NovaWakeWalkDoor _wake_door;
} Nova_CountDownLatch;

/* ── Timer callback (defined after Nova_CountDownLatch) ─────────── */

static void _nova_cdl_tlf_timer_cb(uv_timer_t* h) {
    NovaCDLTLFHandle* handle = (NovaCDLTLFHandle*)h->data;
    Nova_CountDownLatch* cdl = (Nova_CountDownLatch*)handle->cdl;
    NOVA_DWAKE(dw);
    nova_park_mutex_lock(&cdl->mu);
    NovaCDLWaiter* w = (NovaCDLWaiter*)handle->waiter;
    if (w != NULL) {
        /* Timer won the race: the waiter leaves the queue, its outcome is
         * TIMED_OUT, its fiber's wake is won under cdl->mu and dispatched
         * after the unlock. */
        mco_coro* co = w->co;
        if (w->prev) w->prev->next = w->next;
        else         cdl->head = w->next;
        if (w->next) w->next->prev = w->prev;
        else         cdl->tail = w->prev;
        w->outcome = NOVA_WAIT_TIMED_OUT;
        handle->waiter = NULL;
        _nova_dwake_add(&dw, co);
    }
    /* waiter == NULL: count reached 0 first, or the waiter was cancelled.
     * Timer fires as a no-op. */
    NOVA_DWAKE_EXIT(cdl, &dw, nova_park_mutex_unlock(&cdl->mu));
    uv_close((uv_handle_t*)h, _nova_cdl_tlf_close_cb);
}

/* ── Internal helper: wake all waiters (called with mu held, unlocks inside) */

/* The waiter records live on the stacks of the waiters and the timer
 * handles are freed by the timer's close callback: both are the
 * waiter's to leave with. So the walk stays under cdl->mu -- a waiter can
 * leave its record only by taking that lock (nova_sync_wait_handoff), and
 * the timer callback finds handle->waiter NULL and closes the handle
 * without touching a record. Registry 221.1 (walk after unlock): the walk
 * used to run after the unlock, wrote the handle of a waiter whose timer
 * had already fired (SIGSEGV in _nova_cdl_wake_all, 6 of 6) and let the
 * timer mark a woken waiter timed out. The outcome of every waiter is
 * the lock, before its fiber is woken by pointer; the
 * fiber's own resume reads it. The wake is won under cdl->mu and
 * DISPATCHED after the unlock: a fiber resumed from under the lock turns
 * straight back on it (it leaves through nova_sync_wait_handoff, which
 * takes cdl->mu). */
static inline void _nova_cdl_wake_all(Nova_CountDownLatch* cdl) {
    NOVA_DWAKE(dw);
    NovaCDLWaiter* w = cdl->head;
    cdl->head = NULL;
    cdl->tail = NULL;
    while (w) {
        NovaCDLWaiter* nxt = w->next;
        mco_coro* co = w->co;
        /* For await_for waiters: nullify handle->waiter so timer_cb becomes a
         * no-op when it eventually fires. */
        if (w->tlf_handle) w->tlf_handle->waiter = NULL;
        w->outcome = NOVA_WAIT_READY;
        _nova_dwake_add(&dw, co);
        w = nxt;
    }
    NOVA_DWAKE_EXIT(cdl, &dw, nova_park_mutex_unlock(&cdl->mu));
    /* Test door: whatever the waker still does with the records after the
     * unlock happens inside the hold. Nothing does. */
    _nova_wake_walk_door(&cdl->_wake_door, cdl);
}

/* ── Constructor ────────────────────────────────────────────────── */

static inline Nova_CountDownLatch* Nova_CountDownLatch_static_new(nova_int count) {
    /* Unconditional invariant check — not NOVA_SYNC_ASSERT (Plan 103.5 pattern).
     * count == 0 would mean "already done" with no way to count down, which is
     * always a programmer error. */
    if (count <= 0) {
        Nova_Fail_fail(nova_str_from_cstr("CountDownLatch.new: count must be > 0"));
        nova_throw(nova_str_from_cstr("CountDownLatch.new: count must be > 0"));
    }
    /* Plan 103.3 GC-race fix: alloc uncollectable prevents Boehm GC from
     * freeing the latch while a worker thread holds it on a shadow stack
     * during M:N scheduler materialization on Windows. */
    Nova_CountDownLatch* cdl =
        (Nova_CountDownLatch*)nova_alloc_uncollectable(sizeof(Nova_CountDownLatch));
    nova_park_mutex_init(&cdl->mu);
    cdl->count = (int)count;
    cdl->head  = NULL;
    cdl->tail  = NULL;
    memset(&cdl->_wake_door, 0, sizeof(cdl->_wake_door));
    return cdl;
}

/* ── count_down() ───────────────────────────────────────────────── */

static inline nova_unit Nova_CountDownLatch_method_count_down(Nova_CountDownLatch* cdl) {
    nova_park_mutex_lock(&cdl->mu);
    if (cdl->count == 0) {
        /* Saturating at 0: no-op (Java parity). Not a panic. */
        nova_park_mutex_unlock(&cdl->mu);
        return NOVA_UNIT;
    }
    cdl->count -= 1;
    if (cdl->count == 0) {
        _nova_cdl_wake_all(cdl);   /* unlocks inside */
    } else {
        nova_park_mutex_unlock(&cdl->mu);
    }
    return NOVA_UNIT;
}

/* ── count_down_n(n) ────────────────────────────────────────────── */

static inline nova_unit Nova_CountDownLatch_method_count_down_n(Nova_CountDownLatch* cdl,
                                                                  nova_int n) {
    nova_park_mutex_lock(&cdl->mu);
    if (cdl->count == 0) {
        /* Already at 0: saturating no-op. */
        nova_park_mutex_unlock(&cdl->mu);
        return NOVA_UNIT;
    }
    if (n <= 0) {
        /* Negative or zero n: no-op. */
        nova_park_mutex_unlock(&cdl->mu);
        return NOVA_UNIT;
    }
    /* Saturating subtract: clamp to 0 instead of going negative. */
    if (n >= (nova_int)cdl->count) {
        cdl->count = 0;
    } else {
        cdl->count -= (int)n;
    }
    if (cdl->count == 0) {
        _nova_cdl_wake_all(cdl);   /* unlocks inside */
    } else {
        nova_park_mutex_unlock(&cdl->mu);
    }
    return NOVA_UNIT;
}

/* ── await() ────────────────────────────────────────────────────── */

NOVA_HANDOFF_LIST_FN(Nova_CountDownLatch, NovaCDLWaiter, head, tail, cdl)

static inline nova_unit Nova_CountDownLatch_method_await(Nova_CountDownLatch* cdl) {
    nova_park_mutex_lock(&cdl->mu);
    if (cdl->count == 0) {
        /* Fast path: already done. */
        nova_park_mutex_unlock(&cdl->mu);
        return NOVA_UNIT;
    }
    if (_nova_active_slot < 0) {
        /* Not a fiber: nothing to park, nobody holds a pointer to wake --
         * poll the count with a bound, then sleeping. */
        nova_park_mutex_unlock(&cdl->mu);
        for (int attempt = 0;; attempt++) {
            _nova_wait_thread_sleep(_nova_wait_poll_pause(attempt, -1));
            nova_park_mutex_lock(&cdl->mu);
            nova_bool done = (cdl->count == 0);
            nova_park_mutex_unlock(&cdl->mu);
            if (done) return NOVA_UNIT;
        }
    }
    /* Fiber path: register as waiter and park atomically with mu release.
     * park_with_unlock parks the fiber first, then releases the mutex.
     * This prevents lost-wakeup: count_down cannot fire the wakeup until
     * after the fiber is registered in the scheduler's park queue. */
    NovaCDLWaiter w;
    w.co         = mco_running();
    w.scope      = _nova_active_scope;
    w.slot       = _nova_active_slot;
    w.next       = NULL;
    w.prev       = cdl->tail;
    w.outcome    = NOVA_WAIT_WAITING;
    w.tlf_handle = NULL;
    if (cdl->tail) cdl->tail->next = &w;
    else           cdl->head = &w;
    cdl->tail = &w;
        /* [registry 221.1 masked-cancel handoff] Return only when count_down() detached the waiter. */
    {
        NovaSyncHandoff _h = { cdl, &w, &cdl->mu, _nova_cdl_handoff_linked,
                               _nova_cdl_handoff_unlink, NULL,
                               _nova_active_scope, _nova_active_slot, 0 };
        if (!nova_sync_wait_handoff(&_h)) nova_sync_throw_wait_cancel(&_h);
    }
    /* Resumed: count reached 0 — all waiters woken, each with outcome READY. */
    return NOVA_UNIT;
}

/* ── try_await() ────────────────────────────────────────────────── */

static inline nova_bool Nova_CountDownLatch_method_try_await(Nova_CountDownLatch* cdl) {
    nova_park_mutex_lock(&cdl->mu);
    nova_bool done = (nova_bool)(cdl->count == 0);
    nova_park_mutex_unlock(&cdl->mu);
    return done;
}

/* ── await_for(Duration) ────────────────────────────────────── */

/* Park up to timeout waiting for count to reach 0.
 * Returns true if count reached 0, false if timeout expired.
 * timeout <= 0: behaves as try_await() (non-blocking).
 * Fiber path: arms a libuv timer; parks until count==0 or timer fires.
 * Not a fiber: poll with a bound until the deadline. */
static inline nova_bool Nova_CountDownLatch_method_await_for(Nova_CountDownLatch* cdl,
                                                                   void* timeout) {
    /* timeout is Nova_Duration* — void* avoids include-order dep;
     * first field is int64_t nanos. */
    int64_t nanos = *(int64_t*)timeout;
    if (nanos <= 0) return Nova_CountDownLatch_method_try_await(cdl);

    /* Fast path: already done? */
    nova_park_mutex_lock(&cdl->mu);
    if (cdl->count == 0) {
        nova_park_mutex_unlock(&cdl->mu);
        return true;
    }

    if (_nova_active_slot < 0) {
        /* Not a fiber: poll with a bound until the deadline. */
        nova_park_mutex_unlock(&cdl->mu);
        int64_t deadline = time_monotonic_ns() + nanos;
        for (int attempt = 0;; attempt++) {
            _nova_wait_thread_sleep(_nova_wait_poll_pause(attempt, deadline - time_monotonic_ns()));
            nova_park_mutex_lock(&cdl->mu);
            nova_bool done = (cdl->count == 0);
            nova_park_mutex_unlock(&cdl->mu);
            if (done) return true;
            if (time_monotonic_ns() >= deadline) return false;
        }
    }

    /* Fiber path: set up libuv timer + register as timed waiter. */
    uint64_t delay_ms = (uint64_t)((nanos + 999999LL) / 1000000LL);
    if (delay_ms == 0) delay_ms = 1;

    /* Allocate timer handle on heap (libuv owns until close_cb frees it). */
    NovaCDLTLFHandle* handle =
        (NovaCDLTLFHandle*)malloc(sizeof(NovaCDLTLFHandle));
    if (!handle) {
        nova_park_mutex_unlock(&cdl->mu);
        fprintf(stderr, "nova: CountDownLatch.await_for: malloc failed\n");
        abort();
    }
    handle->cdl        = (void*)cdl;
    handle->timer.data = handle;

    /* Waiter struct is on the fiber's stack — valid until the fiber returns. */
    NovaCDLWaiter w;
    w.co         = mco_running();
    w.scope      = _nova_active_scope;
    w.slot       = _nova_active_slot;
    w.outcome    = NOVA_WAIT_WAITING;
    w.tlf_handle = handle;
    handle->waiter = &w;

    /* Enqueue waiter (under mu held since fast-path check above). */
    w.next = NULL;
    w.prev = cdl->tail;
    if (cdl->tail) cdl->tail->next = &w;
    else           cdl->head = &w;
    cdl->tail = &w;

    /* Start timer (safe to call under mu — doesn't block). */
    int rc = uv_timer_init(nova_current_loop(), &handle->timer);
    if (rc != 0) {
        /* Remove waiter from queue and bail. */
        _nova_cdl_handoff_unlink(cdl, &w, NULL);
        nova_park_mutex_unlock(&cdl->mu);
        free(handle);
        return false;
    }
    rc = nova_timer_start_rel(&handle->timer, _nova_cdl_tlf_timer_cb, delay_ms);
    if (rc != 0) {
        _nova_cdl_handoff_unlink(cdl, &w, NULL);
        nova_park_mutex_unlock(&cdl->mu);
        uv_close((uv_handle_t*)&handle->timer, _nova_cdl_tlf_close_cb);
        return false;
    }

    /* Park atomically with mu release. */
        /* [registry 221.1 masked-cancel handoff] Return only when count_down() detached the waiter, or with the timer. */
    {
        NovaSyncHandoff _h = { cdl, &w, &cdl->mu, _nova_cdl_handoff_linked,
                               _nova_cdl_handoff_unlink, _nova_cdl_handoff_retire,
                               _nova_active_scope, _nova_active_slot, 0 };
        if (!nova_sync_wait_handoff(&_h)) nova_sync_throw_wait_cancel(&_h);
    }
    /* Resumed with one outcome: READY (count reached 0, written by
     * count_down) or TIMED_OUT (the timer fired), both under cdl->mu before
     * the wake. Read it under the same lock, never as a plain load across
     * threads. */
    nova_park_mutex_lock(&cdl->mu);
    nova_bool ready = (w.outcome == NOVA_WAIT_READY);
    nova_park_mutex_unlock(&cdl->mu);
    return ready;
}

/* Test door (registry 221.1, walk after unlock): how many fibers are
 * queued on `this` in await() / await_for(). Observability only. */
static inline nova_int nova_fn_cdl_waiter_count(Nova_CountDownLatch* cdl) {
    nova_int n = 0;
    nova_park_mutex_lock(&cdl->mu);
    for (NovaCDLWaiter* it = cdl->head; it; it = it->next) n++;
    nova_park_mutex_unlock(&cdl->mu);
    return n;
}

/* Test door (registry 221.1, walk after unlock): the CountDownLatch
 * counterpart of wg_wake_walk_door_arm: park the calling fiber until the
 * waker of `this` (count_down driving the count to zero) has released
 * the lock with the waiter list in hand, and holds there until
 * cdl_wake_walk_door_release(). Fixtures only. */
static inline nova_unit nova_fn_cdl_wake_walk_door_arm(Nova_CountDownLatch* cdl) {
    _nova_wake_walk_door_arm(&cdl->_wake_door, cdl);
    return NOVA_UNIT;
}

/* See nova_fn_wg_wake_walk_door_state. */
static inline nova_int nova_fn_cdl_wake_walk_door_state(Nova_CountDownLatch* cdl) {
    return (nova_int)__atomic_load_n(&cdl->_wake_door.armed, __ATOMIC_ACQUIRE);
}

static inline nova_unit nova_fn_cdl_wake_walk_door_release(Nova_CountDownLatch* cdl) {
    _nova_wake_walk_door_release(&cdl->_wake_door);
    return NOVA_UNIT;
}

/* ── current_count() ────────────────────────────────────────────── */

/* Best-effort snapshot of current count. May be stale by the time
 * the caller reads the result. Not for synchronization — only for
 * observability (debugging, metrics). */
static inline nova_int Nova_CountDownLatch_method_current_count(Nova_CountDownLatch* cdl) {
    nova_park_mutex_lock(&cdl->mu);
    nova_int c = (nova_int)cdl->count;
    nova_park_mutex_unlock(&cdl->mu);
    return c;
}

#endif /* NOVA_RT_SYNC_COUNTDOWN_LATCH_H */
