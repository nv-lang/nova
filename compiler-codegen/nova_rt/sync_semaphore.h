// SPDX-License-Identifier: MIT OR Apache-2.0
// Plan 103.4 — Semaphore (Agent A)
//
// Fiber-aware counting semaphore. Bounded permits (M11).
// Fair FIFO waiter queue (Plan 103.3 M6 consistency).
//
// Included from sync_primitives.h after all other sync headers.
// Depends on: nova_sched_park_with_unlock, nova_goready, nova_alloc_uncollectable,
//             Nova_Fail_fail, nova_throw, uv_timer_*, _nova_active_scope/slot,
//             time_monotonic_ns, NovaMutexTLFHandle pattern.
//
// Waiting rules (docs/dev/mn-coding-conventions.md §16, Vela rework):
//  - A waiter record carries its fiber (mco_coro*). The waker reads the
//    pointer under s->mu, while the record is still linked, and wakes by it
//    (nova_goready); nothing is woken by slot.
//  - One outcome word per acquire (outcome). The waker writes READY under
//    s->mu together with the transfer of the permits and the dequeue; the
//    timer callback writes TIMED_OUT under s->mu together with the dequeue.
//    A waiter that leaves by cancel unlinks its record under s->mu itself
//    and throws there: it holds no permits, one wait, one outcome.
//  - Whoever takes a waiter off the head of the queue -- release_n() by
//    transfer, the timer, a cancel -- wakes the queue behind it under the
//    same lock: FIFO stops at the head's request, so the waiters behind it
//    were held for a request that is gone (registry 221.1, cancel head;
//    the same for a head that times out).
//  - A caller that is not a fiber has no coroutine to park and no pointer
//    anyone could wake: it polls with a bound (NOVA_WAIT_POLL_SPINS attempts
//    back to back, then the OS thread sleeps between attempts).
//
// Naming convention: Nova_Semaphore_{static|method}_<name>[_<suffix>].
// All runtime invariants are unconditional (fire in Dev AND Release — per
// Plan 103.5 Discovery: NOVA_SYNC_ASSERT is a no-op in Dev mode, avoided).

#ifndef NOVA_RT_SYNC_SEMAPHORE_H
#define NOVA_RT_SYNC_SEMAPHORE_H

#include <stdio.h>    /* fprintf — malloc-failure diagnostics */
#include <stdlib.h>   /* abort/malloc/free — NovaSemaphoreTLFHandle (raw-malloc'd, not GC-managed) */
#include "timer_start.h"

/* ── Semaphore TLF (timer) handle ─────────────────────────────────────────
 *
 * Used by acquire_for(Duration): raw-malloc'd (NOT GC-managed).
 * Lifecycle: allocated in acquire_for before park; freed in close_cb.
 * Protocol (under sem->mu):
 *  - acquire_for: alloc handle, enqueue timed waiter, start timer, park.
 *  - On acquire (release transfers permits): set handle->waiter=NULL, wake.
 *    Timer fires later, sees waiter==NULL, calls uv_close.
 *  - On timeout (timer fires first): remove waiter from queue, write its
 *    outcome TIMED_OUT, set handle->waiter=NULL, wake fiber by pointer.
 *  - On cancel (the waiter leaves without permits): handle->waiter=NULL
 *    under s->mu (handoff retire). */
typedef struct NovaSemaphoreTLFHandle {
    uv_timer_t  timer;    /* embedded; must be first (timer.data = handle) */
    void*       sem;      /* Nova_Semaphore* — void* avoids forward-decl dep */
    void*       waiter;   /* NovaSemaphoreWaiter* or NULL */
} NovaSemaphoreTLFHandle;

static void _nova_sem_tlf_close_cb(uv_handle_t* h) {
    free(h->data);  /* free NovaSemaphoreTLFHandle (raw malloc) */
}

/* ── Semaphore waiter ──────────────────────────────────────────────────────
 *
 * Stack-allocated in the parking fiber's call frame — same pattern as
 * NovaMutexWaiter. Safe because the fiber stack (8 MB) persists until resume.
 * Every field is set by its acquirer; tlf_handle=NULL for plain acquire() callers. */
typedef struct NovaSemaphoreWaiter {
    mco_coro*                   co;              /* the waiting fiber: woken by this pointer */
    NovaFiberQueue*             scope;           /* park address (scope, slot) of the fiber */
    int                         slot;
    struct NovaSemaphoreWaiter* next;
    struct NovaSemaphoreWaiter* prev;
    nova_int                    permits_needed;  /* 1 for acquire(); n for acquire_n(n) */
    int                         outcome;         /* NOVA_WAIT_*; written under s->mu */
    NovaSemaphoreTLFHandle*     tlf_handle;      /* NULL for plain waiters */
} NovaSemaphoreWaiter;

/* ── Nova_Semaphore ────────────────────────────────────────────────────────
 *
 * Fiber-aware counting semaphore. Bounded permits (M11): `new(permits)` sets
 * the initial count. Permits may exceed initial via over-release (D170 §2:
 * Java-compatible — no over-release panic in V1; W_SEMAPHORE_OVER_RELEASE
 * warning is a V2 optional addition).
 *
 * Fair FIFO: waiters queued in FIFO order. FIFO fairness invariant:
 *   if head waiter needs k permits and available < k → stop waking (even if
 *   later waiters could be satisfied). Prevents starvation of large acquire_n.
 *
 * NOT reentrant acquire: calling acquire() while already holding a permit is
 * not tracked. Deadlock possible if permits exhausted and caller re-acquires. */
/* The semaphore's state word (the same scheme as the Mutex's): the low bits
 * are the available permits, bit 62 says a waiter is queued. The word is THE
 * count: s->mu guards the queue only, and only the slow paths take it.
 *
 *   acquire():  a load and one CAS (permits -> permits - n). One atomic
 *               instruction when a permit is there and nobody queues for it.
 *   release():  one xadd. On the way with no waiter it is the whole release.
 *
 * The WAITING bit is what keeps the fast path from jumping the queue: a
 * take succeeds only on a word without it, and while a waiter is queued the
 * permits are handed over under s->mu, in arrival order (FIFO fairness).
 * Why the release is a locked instruction and not a store -- the same hole
 * and the same carriers as for the Mutex (sync_primitives.h, the state word
 * of the Mutex). Rule В3: a waiter publishes the bit under s->mu BEFORE the
 * park that releases s->mu. */
#define NOVA_SEM_WAITING     ((nova_int)0x4000000000000000LL)
#define NOVA_SEM_PERMITS_MAX ((nova_int)0x3FFFFFFFFFFFFFFFLL)

/* Rule В4: the slow path tries on the word this many times, then queues --
 * the Mutex's rule and bound (sync_primitives.h, NOVA_MUTEX_SPIN_ATTEMPTS). */
#define NOVA_SEM_SPIN_ATTEMPTS 1024

typedef struct {
    nova_park_mutex_t          mu;       /* guards the waiter list */
    nova_int              st;       /* NOVA_SEM_WAITING | available permits */
    NovaSemaphoreWaiter*  head;     /* FIFO front */
    NovaSemaphoreWaiter*  tail;     /* FIFO back */
} Nova_Semaphore;

/* The available permits: the word without its waiter bit. */
static inline nova_int _nova_sem_permits(const Nova_Semaphore* s) {
    return __atomic_load_n(&s->st, __ATOMIC_ACQUIRE) & ~NOVA_SEM_WAITING;
}

/* Take n permits: only from a word that has them and says no waiter is
 * queued (FIFO: a waiter would be jumped). Returns false ONLY for one of
 * those two reasons -- never because the word changed under the take.
 *
 * The CAS is on the word that was read. When it fails, another thread has
 * just released or taken a permit: that is not "no permit", and a take that
 * said so refused admission while permits were free (registry 221.1, the
 * entry "Semaphore.try_acquire() refuses a permit that is there": an HTTP
 * 503 from a listener whose inflight semaphore was almost empty; carrier
 * semaphore_try_acquire_no_false_refusal.nv). So the word is read again.
 * The same form as the donors: Go cansemacquire (runtime/sema.go, a loop
 * of load-then-Cas that ends when the count reads 0) and glibc's
 * sem_trywait (a compare-and-exchange loop that ends when the count reads
 * 0). This is not a wait and has no bound to keep: every lost CAS is
 * another thread's won one, and the loop ends the moment the word says
 * there is nothing to take. */
static inline nova_bool _nova_sem_try_take(Nova_Semaphore* s, nova_int n) {
    for (;;) {
        nova_int old = __atomic_load_n(&s->st, __ATOMIC_ACQUIRE);
        if (old < n || old > NOVA_SEM_PERMITS_MAX) return false;
        nova_int expected = old;
        if (__atomic_compare_exchange_n(&s->st, &expected, old - n, false,
                                        __ATOMIC_ACQUIRE, __ATOMIC_RELAXED))
            return true;
    }
}

/* Under s->mu: the queue is empty -- the word stops saying a waiter is
 * queued. An exchange, not a store: a fast release may be adding a permit
 * to the word right now. Every path that unlinks the last waiter ends in
 * _nova_sem_wake_waiters, which calls it. */
static inline void _nova_sem_waiting_clear(Nova_Semaphore* s) {
    if (!s->head)
        __atomic_fetch_and(&s->st, ~NOVA_SEM_WAITING, __ATOMIC_ACQ_REL);
}

/* Forward-declare timer callback (defined after Nova_Semaphore). */
static void _nova_sem_tlf_timer_cb(uv_timer_t* h);

/* ── Constructor ───────────────────────────────────────────────────────────
 *
 * Plan 103.3 GC-race fix: uncollectable allocation (same as Mutex/RwLock/
 * ReentrantMutex). Windows M:N armed mode may trigger GC during
 * _ensure_materialized before the Nova GC roots capture this pointer. */
static inline Nova_Semaphore* Nova_Semaphore_static_new(nova_int permits) {
    /* Unconditional: permits must be >= 0 (fires in Dev AND Release). */
    if (permits < 0) {
        Nova_Fail_fail(nova_str_from_cstr(
            "Semaphore.new: initial permits must be >= 0"));
        nova_throw(nova_str_from_cstr(
            "Semaphore.new: initial permits must be >= 0"));
    }
    Nova_Semaphore* s = (Nova_Semaphore*)nova_alloc_uncollectable(sizeof(Nova_Semaphore));
    nova_park_mutex_init(&s->mu);
    __atomic_store_n(&s->st, (nova_int)permits, __ATOMIC_RELAXED);
    s->head    = NULL;
    s->tail    = NULL;
    return s;
}

/* ── Internal: dequeue a waiter (under s->mu held) ─────────────────────── */

static void _nova_sem_dequeue(Nova_Semaphore* s, NovaSemaphoreWaiter* w) {
    if (w->prev) w->prev->next = w->next;
    else         s->head = w->next;
    if (w->next) w->next->prev = w->prev;
    else         s->tail = w->prev;
}

/* ── Internal: wake front-of-queue waiters (under s->mu held) ─────────────
 *
 * Pops head waiters while permits >= head->permits_needed (FIFO fairness).
 * A record leaves the queue only here, in the timer callback or by its own
 * fiber's cancel -- all under s->mu -- so every record still in the queue is
 * waiting. On each wake the permits are transferred, the outcome is written
 * READY and the record is dequeued under the lock, BEFORE the fiber is woken
 * by pointer: on resume the waiter does NOT re-check. */
static inline void _nova_sem_wake_waiters(Nova_Semaphore* s, NovaDWake* dw) {
    while (s->head) {
        NovaSemaphoreWaiter* w = s->head;
        /* FIFO: stop if head needs more permits than available. */
        if (_nova_sem_permits(s) < w->permits_needed) break;
        mco_coro* co = w->co;
        /* Transfer permits — deducted before wake (waiter does NOT re-check).
         * An exchange: a fast release adds to the same word. */
        __atomic_fetch_add(&s->st, -(nova_int)w->permits_needed, __ATOMIC_ACQ_REL);
        _nova_sem_dequeue(s, w);
        w->outcome = NOVA_WAIT_READY;
        /* Nullify tlf_handle->waiter so timer_cb becomes no-op on timeout race. */
        if (w->tlf_handle) w->tlf_handle->waiter = NULL;
        _nova_dwake_add(dw, co);
    }
    /* The last waiter is gone: the word stops saying a waiter is queued. */
    _nova_sem_waiting_clear(s);
}

/* ── acquire_n(n) ──────────────────────────────────────────────────────────
 *
 * Acquire n permits atomically. Parks until n permits available.
 * Fair FIFO: if waiters are queued OR permits < n, enqueue self.
 * Unconditional: n must be >= 1. */
NOVA_HANDOFF_LIST_FN(Nova_Semaphore, NovaSemaphoreWaiter, head, tail, sem)

/* A waiter that leaves the queue by cancel: the waiters behind it may now
 * fit the permits (FIFO stopped at its request). release_n() is the only
 * other waker, so the leaving head wakes the queue itself (registry 221.1,
 * a cancelled head left the tail parked for good). Without a timer there is
 * nothing else to retire. */
static void _nova_sem_handoff_retire_untimed(void* res, void* w, NovaDWake* dw) {
    (void)w;
    _nova_sem_wake_waiters((Nova_Semaphore*)res, dw);
}

/* The same leave of a TIMED waiter: its pending timer becomes a no-op, and
 * the queue behind it is woken. */
static void _nova_sem_handoff_retire_timed(void* res, void* w, NovaDWake* dw) {
    _nova_sem_handoff_retire(res, w, dw);
    _nova_sem_wake_waiters((Nova_Semaphore*)res, dw);
}

static inline nova_unit Nova_Semaphore_method_acquire_n(Nova_Semaphore* s, nova_int n) {
    if (n <= 0) {
        Nova_Fail_fail(nova_str_from_cstr(
            "Semaphore.acquire_n: n must be >= 1"));
        nova_throw(nova_str_from_cstr(
            "Semaphore.acquire_n: n must be >= 1"));
    }
    /* The fast path: one CAS on the word. Rule В4: NOVA_SEM_SPIN_ATTEMPTS
     * more tries, then the queue. */
    if (_nova_sem_try_take(s, n)) return NOVA_UNIT;
    if (_nova_sync_may_spin()) {
        for (int attempt = 0; attempt < NOVA_SEM_SPIN_ATTEMPTS; attempt++) {
            if (_nova_sem_try_take(s, n)) return NOVA_UNIT;
            _nova_sync_spin_pause();
        }
    }

    if (_nova_active_slot < 0) {
        /* Not a fiber: nothing to park, nobody holds a pointer to wake --
         * poll with a bound, then sleeping. Same fairness as the word: no
         * permits while the queue is non-empty. */
        for (int attempt = 0;; attempt++) {
            _nova_wait_thread_sleep(_nova_wait_poll_pause(attempt, -1));
            nova_park_mutex_lock(&s->mu);
            if (s->head == NULL && _nova_sem_permits(s) >= n) {
                __atomic_fetch_add(&s->st, -(nova_int)n, __ATOMIC_ACQ_REL);
                nova_park_mutex_unlock(&s->mu);
                return NOVA_UNIT;
            }
            nova_park_mutex_unlock(&s->mu);
        }
    }
    /* Fiber path: queue at tail under s->mu and park.
     *
     * Publish the waiter bit, THEN look at the permits -- the one order
     * that cannot miss a release. A release's add that ran before the
     * publish found no waiter and wakes nobody, but its permits are in the
     * word, and the look after the publish takes them. An add that runs
     * after the publish finds the bit and hands the permits over under
     * s->mu, which this waiter holds until its park has switched out. */
    NovaSemaphoreWaiter w;
    w.co              = mco_running();
    w.scope           = _nova_active_scope;
    w.slot            = _nova_active_slot;
    w.next            = NULL;
    w.permits_needed  = n;
    w.outcome         = NOVA_WAIT_WAITING;
    w.tlf_handle      = NULL;
    nova_park_mutex_lock(&s->mu);
    __atomic_fetch_or(&s->st, NOVA_SEM_WAITING, __ATOMIC_ACQ_REL);
    if (s->head == NULL && _nova_sem_permits(s) >= n) {
        __atomic_fetch_add(&s->st, -(nova_int)n, __ATOMIC_ACQ_REL);
        _nova_sem_waiting_clear(s);
        nova_park_mutex_unlock(&s->mu);
        return NOVA_UNIT;
    }
    w.prev = s->tail;
    if (s->tail) s->tail->next = &w;
    else         s->head = &w;
    s->tail = &w;
    /* park_with_unlock: parks fiber first, then releases mu atomically.
     * Prevents lost-wakeup race (release_n cannot fire before park registered). */
        /* [registry 221.1 masked-cancel handoff] Return only with the permits: a dequeued waiter holds them and its
     * Permit guard releases them on the later CANCEL unwind. */
    {
        NovaSyncHandoff _h = { s, &w, &s->mu, _nova_sem_handoff_linked,
                               _nova_sem_handoff_unlink, _nova_sem_handoff_retire_untimed,
                               _nova_active_scope, _nova_active_slot, 0 };
        if (!nova_sync_wait_handoff(&_h)) nova_sync_throw_wait_cancel(&_h);
    }
    /* Resumed with outcome READY: the permits were transferred, and the
     * record dequeued, by _nova_sem_wake_waiters under s->mu before the wake. */
    return NOVA_UNIT;
}

/* ── acquire() ─────────────────────────────────────────────────────────── */
/* Plan 103.9: Nova_Semaphore_method_acquire returns Nova_Permit* (V2 guard API).
 * Old callers discarding the result still compile — C ignores non-void returns. */
static inline Nova_Permit* Nova_Semaphore_method_acquire(Nova_Semaphore* s) {
    Nova_Semaphore_method_acquire_n(s, 1);
    Nova_Permit* _p = (Nova_Permit*)nova_alloc(sizeof(Nova_Permit));
    _p->ptr = (nova_int)(uintptr_t)s;
    return _p;
}

/* ── release_n(n) ─────────────────────────────────────────────────────────
 *
 * Release n permits. Increments permits then wakes front-of-queue waiters.
 * D170 §2: over-release (permits > initial) allowed (Java semantics, V1).
 * Unconditional: n must be >= 1. */
static inline nova_unit Nova_Semaphore_method_release_n(Nova_Semaphore* s, nova_int n) {
    if (n <= 0) {
        Nova_Fail_fail(nova_str_from_cstr(
            "Semaphore.release_n: n must be >= 1"));
        nova_throw(nova_str_from_cstr(
            "Semaphore.release_n: n must be >= 1"));
    }
    NOVA_DWAKE(dw);
    /* The fast path: one locked instruction, the whole release when nobody
     * queues. */
    nova_int got = __atomic_add_fetch(&s->st, (nova_int)n, __ATOMIC_ACQ_REL);
    if ((got & ~NOVA_SEM_WAITING) > NOVA_SEM_PERMITS_MAX) {
        __atomic_fetch_add(&s->st, -(nova_int)n, __ATOMIC_ACQ_REL);
        Nova_Fail_fail(nova_str_from_cstr(
            "Semaphore.release_n: permits overflow"));
        nova_throw(nova_str_from_cstr(
            "Semaphore.release_n: permits overflow"));
    }
    if (!(got & NOVA_SEM_WAITING)) return NOVA_UNIT;
    nova_park_mutex_lock(&s->mu);
    /* Won under s->mu, dispatched after its release. */
    _nova_sem_wake_waiters(s, &dw);
    NOVA_DWAKE_EXIT(s, &dw, nova_park_mutex_unlock(&s->mu));
    return NOVA_UNIT;
}

/* ── release() ─────────────────────────────────────────────────────────── */
static inline nova_unit Nova_Semaphore_method_release(Nova_Semaphore* s) {
    return Nova_Semaphore_method_release_n(s, 1);
}

/* ── try_acquire_raw() (private bridge for try_acquire) ─────────────────────────────────────────────────────── */
static inline nova_bool Nova_Semaphore_method_try_acquire_raw(Nova_Semaphore* s) {
    /* One take on the word: fair by construction (no take on a word
     * that says a waiter is queued); false only when there is no permit
     * to take or a waiter is queued. */
    return _nova_sem_try_take(s, 1);
}

/* ── ptr_as_int() ──────────────────────────────────────────────────────
 * Module-private helper for sync.nv's try_acquire_permit(): the Permit
 * record stores the semaphore address (same value acquire() writes), and
 * .nv code cannot read an opaque pointer newtype — this is the only bridge. */
static inline nova_int Nova_Semaphore_method_ptr_as_int(Nova_Semaphore* s) {
    return (nova_int)(uintptr_t)s;
}

/* ── acquire_for(Duration) ─────────────────────────────────────────────
 *
 * Attempt to acquire within timeout. Returns true if acquired, false if
 * timeout expired. timeout <= 0 → behaves as try_acquire().
 * Fiber path: arms a libuv timer; parks until permit acquired or timer fires.
 * Not a fiber: poll with a bound until the deadline.
 *
 * timeout is Nova_Duration* — void* avoids include-order dependency;
 * first field is int64_t nanos. */
static inline nova_bool Nova_Semaphore_method_acquire_for_raw(Nova_Semaphore* s,
                                                               void* timeout) {
    int64_t nanos = *(int64_t*)timeout;
    if (nanos <= 0) return Nova_Semaphore_method_try_acquire_raw(s);

    /* Fast path: one CAS on the word, before any timer setup. Rule В4: a
     * bounded number of tries, then the deadline path. */
    if (_nova_sem_try_take(s, 1)) return true;
    if (_nova_sync_may_spin()) {
        for (int attempt = 0; attempt < NOVA_SEM_SPIN_ATTEMPTS; attempt++) {
            if (_nova_sem_try_take(s, 1)) return true;
            _nova_sync_spin_pause();
        }
    }
    int64_t deadline = time_monotonic_ns() + nanos;

    if (_nova_active_slot < 0) {
        /* Not a fiber: poll with a bound until the deadline. */
        for (int attempt = 0;; attempt++) {
            _nova_wait_thread_sleep(_nova_wait_poll_pause(attempt, deadline - time_monotonic_ns()));
            nova_park_mutex_lock(&s->mu);
            if (s->head == NULL && _nova_sem_permits(s) > 0) {
                __atomic_fetch_add(&s->st, -(nova_int)1, __ATOMIC_ACQ_REL);
                nova_park_mutex_unlock(&s->mu);
                return true;
            }
            nova_park_mutex_unlock(&s->mu);
            if (time_monotonic_ns() >= deadline) return false;
        }
    }

    /* Fiber path: set up timer + register as timed waiter. */
    uint64_t delay_ms = (uint64_t)((nanos + 999999LL) / 1000000LL);
    if (delay_ms == 0) delay_ms = 1;

    /* Publish the waiter bit, THEN look at the permits (the order of
     * acquire_n). Under s->mu from here on: the park releases it. */
    nova_park_mutex_lock(&s->mu);
    __atomic_fetch_or(&s->st, NOVA_SEM_WAITING, __ATOMIC_ACQ_REL);
    if (s->head == NULL && _nova_sem_permits(s) > 0) {
        __atomic_fetch_add(&s->st, -(nova_int)1, __ATOMIC_ACQ_REL);
        _nova_sem_waiting_clear(s);
        nova_park_mutex_unlock(&s->mu);
        return true;
    }

    /* Allocate timer state on heap (libuv owns until close_cb). */
    NovaSemaphoreTLFHandle* handle = (NovaSemaphoreTLFHandle*)malloc(sizeof(NovaSemaphoreTLFHandle));
    if (!handle) {
        _nova_sem_waiting_clear(s);
        nova_park_mutex_unlock(&s->mu);
        fprintf(stderr, "nova: Semaphore.acquire_for: malloc failed\n");
        abort();
    }
    handle->sem        = (void*)s;
    handle->timer.data = handle;

    /* Stack waiter (valid until fiber returns from this function). */
    NovaSemaphoreWaiter w;
    w.co              = mco_running();
    w.scope           = _nova_active_scope;
    w.slot            = _nova_active_slot;
    w.next            = NULL;
    w.prev            = s->tail;
    w.permits_needed  = 1;
    w.outcome         = NOVA_WAIT_WAITING;
    w.tlf_handle      = handle;
    handle->waiter   = &w;

    /* Enqueue at tail (under mu held since fast-path check above). */
    if (s->tail) s->tail->next = &w;
    else         s->head = &w;
    s->tail = &w;

    /* Start timer. */
    int rc = uv_timer_init(nova_current_loop(), &handle->timer);
    if (rc != 0) {
        /* Remove the waiter and bail. It may be the head the queue was
         * stopped at: wake what fits behind it. */
        NOVA_DWAKE(dw);
        _nova_sem_dequeue(s, &w);
        _nova_sem_wake_waiters(s, &dw);
        NOVA_DWAKE_EXIT(s, &dw, nova_park_mutex_unlock(&s->mu));
        free(handle);
        return false;
    }
    rc = nova_timer_start_rel(&handle->timer, _nova_sem_tlf_timer_cb, delay_ms);
    if (rc != 0) {
        NOVA_DWAKE(dw);
        _nova_sem_dequeue(s, &w);
        _nova_sem_wake_waiters(s, &dw);
        NOVA_DWAKE_EXIT(s, &dw, nova_park_mutex_unlock(&s->mu));
        uv_close((uv_handle_t*)&handle->timer, _nova_sem_tlf_close_cb);
        return false;
    }

    /* Park atomically with mu release. */
        /* [registry 221.1 masked-cancel handoff] Return only with the permits or with the timer. */
    {
        NovaSyncHandoff _h = { s, &w, &s->mu, _nova_sem_handoff_linked,
                               _nova_sem_handoff_unlink, _nova_sem_handoff_retire_timed,
                               _nova_active_scope, _nova_active_slot, 0 };
        if (!nova_sync_wait_handoff(&_h)) nova_sync_throw_wait_cancel(&_h);
    }
    /* Resumed with one outcome: READY (the permit was transferred before
     * the wake) or TIMED_OUT (the timer took the record). */
    return w.outcome == NOVA_WAIT_READY;
}

/* ── available_permits() ───────────────────────────────────────────────────
 *
 * Best-effort observability. NOT for synchronization decisions.
 * Relaxed load: consistent with Plan 103.3 is_locked() pattern. */
/* Test door (registry 221.1, dispatch under the waker's lock): the number
 * of waiters queued on the semaphore. The mutex analogue
 * (nova_fn_mutex_waiter_count): the runtime event a fixture orders its
 * steps by -- "the waiter is in the queue" -- before a release that must
 * wake under the lock. Observability only. */
static inline nova_int nova_fn_sem_waiter_count(Nova_Semaphore* s) {
    nova_int n = 0;
    nova_park_mutex_lock(&s->mu);
    for (NovaSemaphoreWaiter* it = s->head; it; it = it->next) n++;
    nova_park_mutex_unlock(&s->mu);
    return n;
}

static inline nova_int Nova_Semaphore_method_available_permits(const Nova_Semaphore* s) {
    return _nova_sem_permits(s);
}

/* ── Timer callback (fires when acquire_for timeout expires) ───────────
 *
 * Defined after Nova_Semaphore (used Nova_Semaphore* via handle->sem void*).
 * One critical section: the waiter leaves the queue with outcome TIMED_OUT,
 * its fiber is woken by pointer, and the queue that FIFO stopped at its
 * request is woken -- a waiter needing 1 permit behind a head that needed 3
 * and timed out must not wait for the next release_n(). */
static void _nova_sem_tlf_timer_cb(uv_timer_t* h) {
    NovaSemaphoreTLFHandle* handle = (NovaSemaphoreTLFHandle*)h->data;
    Nova_Semaphore* s = (Nova_Semaphore*)handle->sem;
    NOVA_DWAKE(dw);
    nova_park_mutex_lock(&s->mu);
    NovaSemaphoreWaiter* w = (NovaSemaphoreWaiter*)handle->waiter;
    if (w != NULL) {
        /* Timer won the race — remove waiter from FIFO queue. Its wake and
         * the ones of the queue behind it are won under s->mu, dispatched
         * after the unlock. */
        mco_coro* co = w->co;
        _nova_sem_dequeue(s, w);
        w->outcome = NOVA_WAIT_TIMED_OUT;
        handle->waiter = NULL;
        _nova_sem_wake_waiters(s, &dw);
        _nova_dwake_add(&dw, co);
    }
    /* waiter == NULL: release_n() already transferred permits to this
     * waiter, or the waiter was cancelled: no-op. */
    NOVA_DWAKE_EXIT(s, &dw, nova_park_mutex_unlock(&s->mu));
    uv_close((uv_handle_t*)h, _nova_sem_tlf_close_cb);
}

#endif /* NOVA_RT_SYNC_SEMAPHORE_H */
