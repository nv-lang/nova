// SPDX-License-Identifier: MIT OR Apache-2.0
// Plan 103.4 — Barrier (CyclicBarrier-style, reusable N-party rendezvous).
// Included from sync_primitives.h via AGENT-B marker after array.h + effects.h.
//
// Design (Ф.2):
//  - Nova_Barrier holds mu + arrived_count + generation + broken flag + FIFO waiter list.
//  - wait(): last arrival (index = parties_total-1) completes the round — increments
//    generation, resets arrived_count, wakes all parked waiters.
//  - wait_with_action(): same as wait(), but last arrival executes action BEFORE waking
//    other waiters (mutex released during action to avoid re-entrancy deadlock).
//  - wait_for(timeout Duration): libuv timer pattern (Plan 103.3 M6); on timeout the
//    timer callback marks ALL current waiters as broken and leaves barrier broken.
//  - reset(): force-break; marks all current waiters broken, wakes them; resets
//    arrived_count=0, generation++, broken=false (ready for fresh use).
//  - is_broken(): atomic-load of broken flag (best-effort; no mutex needed).
//
// Waiting rules (docs/dev/mn-coding-conventions.md §16, Vela rework):
//  - A waiter record carries its fiber (mco_coro*). The waker reads the pointer
//    under b->mu and wakes by it (nova_goready); nothing is woken by slot.
//  - One outcome word per wait (outcome), written under b->mu by the side that
//    ends the wait; the fiber that leaves by cancel writes its own CANCELLED by
//    throwing, after it unlinked the record under the same lock.
//  - A round completes and is released in ONE critical section: the records
//    leave the list and are woken before b->mu is released. A record is never
//    walked after the unlock — a waiter woken by a cancel fan-out in that gap
//    would have returned and freed it (the CountDownLatch class, c03a38c85).
//  - wait_with_action() is the one path with a step between "complete" and
//    "release": the action. The completed round's records stay LINKED and
//    READY while it runs, so a fiber that the cancel fan-out wakes meanwhile
//    finds its outcome written, unlinks itself under b->mu and returns its
//    index (readiness beats cancel); it cannot free a record the release is
//    going to walk.
//  - A caller that is not a fiber has no coroutine to park and no pointer
//    anyone could wake: it polls with a bound (at most NOVA_WAIT_POLL_SPINS
//    immediate attempts, then the OS thread sleeps between attempts).
//
// GC: nova_alloc_uncollectable — identical to Mutex (Plan 103.3 GC-race fix).
// Waiter structs: stack-allocated in parking fiber's call frame (same as WaitGroup/Once).
//
// INVARIANTS (unconditional — fire in Dev AND Release, per §Discovery from 103.5):
//  - Nova_Barrier_static_new: parties <= 0 → runtime panic.
//  - wait/wait_with_action: broken barrier → panic (must call reset() first).
//  - wait/wait_with_action returning from a wait that was broken by reset() or by
//    another party's timeout → panic.

#ifndef NOVA_RT_SYNC_BARRIER_H
#define NOVA_RT_SYNC_BARRIER_H

#include <stdio.h>    /* fprintf — malloc-failure diagnostics */
#include <stdlib.h>   /* malloc/free — NovaBarrierTLFHandle (raw-malloc'd, not GC-managed) */
#include <time.h>     /* nanosleep — the poll of a caller that is not a fiber */
#include "timer_start.h"

/* ── Wait node and outcome — shared by sync_barrier.h, sync_condvar.h,
 * sync_countdown_latch.h and sync_semaphore.h (this header is included
 * first of the four) ───────────────────────────────────────────────
 *
 * The eight waiting rules, §16 В1/В2/В4/В6, as the four primitives hold them:
 *  - every waiter record names its fiber (co); the waker reads the pointer
 *    under the primitive's lock, while the record is still linked there, and
 *    wakes by it. A linked record cannot be freed: its fiber leaves only by
 *    taking that lock.
 *  - every wait has ONE outcome word. It is WAITING while the record is the
 *    waiter's to remove, and something else only after the side that ended
 *    the wait wrote it under the primitive's lock.
 *  - a caller that is not a fiber polls with a bound. */

#define NOVA_WAIT_WAITING    0   /* the record is linked, nobody ended the wait */
#define NOVA_WAIT_READY      1   /* the waker handed over what the wait was for */
#define NOVA_WAIT_TIMED_OUT  2   /* the timer ended the wait */
#define NOVA_WAIT_BROKEN     3   /* the primitive was broken by another party / reset() */
#define NOVA_WAIT_NOTIFIED   4   /* Condvar: notify_one() / notify_all() */
#define NOVA_WAIT_INTERRUPTED 5 /* the fiber itself took its record back (no handoff) */

/* The bound of a poll by a caller that is not a fiber: attempts made back
 * to back before the OS thread sleeps between attempts. There is no
 * spinning past it: the thread yields the CPU for the pause. */
#define NOVA_WAIT_POLL_SPINS    64
#define NOVA_WAIT_POLL_SLEEP_NS 1000000LL   /* 1 ms */

/* Nanoseconds to sleep before the next attempt: zero for the first
 * NOVA_WAIT_POLL_SPINS attempts (the bounded spin), the pause afterwards;
 * a wait with a deadline never sleeps past it (remaining_ns < 0: no deadline). */
static inline int64_t _nova_wait_poll_pause(int attempt, int64_t remaining_ns) {
    if (attempt < NOVA_WAIT_POLL_SPINS) return 0;
    int64_t ns = NOVA_WAIT_POLL_SLEEP_NS;
    if (remaining_ns >= 0 && remaining_ns < ns) ns = remaining_ns;
    return ns;
}

/* The OS thread yields the CPU for `ns` nanoseconds. */
static inline void _nova_wait_thread_sleep(int64_t ns) {
    if (ns <= 0) return;
#if defined(_WIN32)
    Sleep((DWORD)((ns + 999999LL) / 1000000LL));
#else
    struct timespec ts;
    ts.tv_sec  = (time_t)(ns / 1000000000LL);
    ts.tv_nsec = (long)(ns % 1000000000LL);
    nanosleep(&ts, NULL);
#endif
}

/* ── Barrier TLF handle (timer-for-wait_for) ─────────────────────────
 *
 * Raw-malloc'd (NOT GC-managed). Lifecycle:
 *   Allocated in wait_for() before park.
 *   Timer_cb or close_cb frees it (via _nova_barrier_tlf_close_cb).
 *
 * Protocol (all under b->mu):
 *   - wait_for(): alloc handle, enqueue timed waiter, start timer, park.
 *   - On normal completion (the round completes): set handle->waiter=NULL
 *     under b->mu, before the waiter is woken. Timer fires later as no-op.
 *   - On timeout (timer fires first): remove waiter, break barrier, wake all,
 *     set handle->waiter=NULL, uv_close.
 *   - On cancel (the waiter leaves without the round): handle->waiter=NULL
 *     under b->mu (handoff retire). Timer fires later as no-op.
 *   - close_cb: frees handle (raw malloc).
 */

typedef struct NovaBarrierTLFHandle {
    uv_timer_t  timer;    /* embedded; MUST be first (timer.data = handle) */
    void*       barrier;  /* Nova_Barrier* — void* avoids forward-decl order issues */
    void*       waiter;   /* NovaBarrierWaiter* or NULL when no longer needed */
} NovaBarrierTLFHandle;

static void _nova_barrier_tlf_close_cb(uv_handle_t* h) {
    free(h->data);   /* free NovaBarrierTLFHandle (raw malloc'd) */
}

/* ── Barrier waiter ──────────────────────────────────────────────── */

typedef struct NovaBarrierWaiter {
    mco_coro*                  co;         /* the waiting fiber: woken by this pointer */
    NovaFiberQueue*           scope;      /* park address (scope, slot) of the fiber */
    int                       slot;
    struct NovaBarrierWaiter* next;
    struct NovaBarrierWaiter* prev;
    nova_int                  my_index;   /* arrival index captured before park */
    nova_int                  my_gen;     /* generation captured before park */
    int                       outcome;    /* NOVA_WAIT_*; written under b->mu */
    NovaBarrierTLFHandle*     tlf_handle; /* NULL for wait() / wait_with_action() */
} NovaBarrierWaiter;

/* ── Barrier ─────────────────────────────────────────────────────── */

/*
 * Nova_Barrier — reusable N-party rendezvous (CyclicBarrier-style).
 *
 * Lifecycle per round:
 *   1. Each of the N fibers calls wait() / wait_with_action() / wait_for().
 *   2. The last arrival (arrived_count == parties_total) resets arrived_count=0,
 *      increments generation, and wakes all parked waiters.
 *   3. A new round can begin immediately.
 *
 * Broken state: set by reset(), by a wait_for() timeout, or when the action
 * of wait_with_action() fails. Any wait() on a broken barrier panics
 * immediately; call reset() to repair.
 *
 * arrived_count is the number of arrivals of the CURRENT generation, parked
 * waiters included: a waiter that leaves by cancel gives its place back
 * (_nova_barrier_handoff_unlink), so a round never completes with fewer
 * live parties than parties_total.
 *
 * Thread-safety: all mutable state under mu. is_broken() uses atomic read.
 * GC: nova_alloc_uncollectable (Plan 103.3 M6 GC-race fix for M:N Windows).
 */
typedef struct {
    nova_park_mutex_t        mu;
    nova_int            parties_total;
    nova_int            arrived_count;
    nova_int            generation;    /* monotonically increasing; wraps on int overflow */
    bool                broken;        /* set by timer_cb (wait_for timeout) or reset() */
    NovaBarrierWaiter*  head;          /* FIFO waiter queue head */
    NovaBarrierWaiter*  tail;          /* FIFO waiter queue tail */
} Nova_Barrier;

/* ── Forward declaration for timer callback ──────────────────────── */
static void _nova_barrier_tlf_timer_cb(uv_timer_t* h);

/* ── Internal helpers (all called under b->mu) ───────────────────── */

/* Enqueue a stack-allocated waiter at the FIFO tail. */
static void _nova_barrier_enqueue(Nova_Barrier* b, NovaBarrierWaiter* w) {
    w->next = NULL;
    w->prev = b->tail;
    if (b->tail) b->tail->next = w;
    else         b->head = w;
    b->tail = w;
}

/* Remove a waiter from the queue. */
static void _nova_barrier_dequeue(Nova_Barrier* b, NovaBarrierWaiter* w) {
    if (w->prev) w->prev->next = w->next;
    else         b->head = w->next;
    if (w->next) w->next->prev = w->prev;
    else         b->tail = w->prev;
}

static nova_bool _nova_barrier_handoff_linked(void* res, void* w) {
    for (NovaBarrierWaiter* it = ((Nova_Barrier*)res)->head; it; it = it->next)
        if (it == (NovaBarrierWaiter*)w) return true;
    return false;
}

/* The cancel leave. The waiter took a place in the round on entry and never
 * got it back: without the rollback the round completed by
 * parties_total - 1 live parties (registry 221.1, 72b120644). Under b->mu. */
static void _nova_barrier_handoff_unlink(void* res, void* w, NovaDWake* dw) {
    (void)dw; /* the rollback of a place wakes nobody */
    Nova_Barrier* b = (Nova_Barrier*)res;
    NovaBarrierWaiter* it = (NovaBarrierWaiter*)w;
    _nova_barrier_dequeue(b, it);
    if (b->generation == it->my_gen && b->arrived_count > 0) b->arrived_count--;
}

/* A timed waiter that leaves without the round: its pending timer becomes
 * a no-op. Under b->mu. */
static void _nova_barrier_handoff_retire(void* res, void* w, NovaDWake* dw) {
    (void)dw; /* retires a timer, wakes nobody */
    (void)res;
    NovaBarrierWaiter* it = (NovaBarrierWaiter*)w;
    if (it->tlf_handle) it->tlf_handle->waiter = NULL;
}

/* Complete a round: reset arrived_count, increment generation, and write
 * the outcome of every waiter of that generation — READY, their timers
 * retired. The records stay LINKED until _nova_barrier_release_gen takes
 * them; they are released in this same critical section, except in
 * wait_with_action(), where the action runs in between. */
static void _nova_barrier_complete_round(Nova_Barrier* b) {
    b->arrived_count = 0;
    b->generation++;
    for (NovaBarrierWaiter* cur = b->head; cur; cur = cur->next) {
        cur->outcome = NOVA_WAIT_READY;
        if (cur->tlf_handle) cur->tlf_handle->waiter = NULL;
    }
}

/* Release a completed or a broken generation: take every waiter of `gen`
 * off the list, give it `outcome` (it replaces the READY a completed round
 * wrote when the release breaks it), and wake it by its own pointer. A
 * record is touched only while it is linked, under b->mu, and its wake is
 * the last access. */
static void _nova_barrier_release_gen(Nova_Barrier* b, nova_int gen, int outcome,
                                      NovaDWake* dw) {
    NovaBarrierWaiter* cur = b->head;
    while (cur) {
        NovaBarrierWaiter* next = cur->next;
        if (cur->my_gen == gen) {
            mco_coro* co = cur->co;
            _nova_barrier_dequeue(b, cur);
            cur->outcome = outcome;
            if (cur->tlf_handle) cur->tlf_handle->waiter = NULL;
            _nova_dwake_add(dw, co);
        }
        cur = next;
    }
}

/* Break every linked waiter — the current round, and a completed round whose
 * action is still running — and wake it by its own pointer. */
static void _nova_barrier_break_all(Nova_Barrier* b, NovaDWake* dw) {
    NovaBarrierWaiter* cur = b->head;
    while (cur) {
        NovaBarrierWaiter* next = cur->next;
        mco_coro* co = cur->co;
        _nova_barrier_dequeue(b, cur);
        cur->outcome = NOVA_WAIT_BROKEN;
        if (cur->tlf_handle) cur->tlf_handle->waiter = NULL;
        _nova_dwake_add(dw, co);
        cur = next;
    }
}

/* Complete the round and release it, in one critical section (b->mu held). */
static void _nova_barrier_complete_and_release(Nova_Barrier* b, NovaDWake* dw) {
    nova_int gen = b->generation;
    _nova_barrier_complete_round(b);
    _nova_barrier_release_gen(b, gen, NOVA_WAIT_READY, dw);
}

/* ── Constructor ─────────────────────────────────────────────────── */

static inline Nova_Barrier* Nova_Barrier_static_new(nova_int parties) {
    /* Unconditional invariant check (fires in Dev AND Release — §Discovery from 103.5). */
    if (parties <= 0) {
        Nova_Fail_fail(nova_str_from_cstr("Barrier.new(): parties must be >= 1"));
        nova_throw(nova_str_from_cstr("Barrier.new(): parties must be >= 1"));
    }
    /* nova_alloc_uncollectable: prevents GC race in M:N scheduler (Plan 103.3 M6 fix).
     * Returns zeroed memory. */
    Nova_Barrier* b = (Nova_Barrier*)nova_alloc_uncollectable(sizeof(Nova_Barrier));
    nova_park_mutex_init(&b->mu);
    b->parties_total = parties;
    b->arrived_count = 0;
    b->generation    = 0;
    b->broken        = false;
    b->head          = NULL;
    b->tail          = NULL;
    return b;
}

/* ── Timer callback (fires when wait_for timeout expires) ──────────
 *
 * If handle->waiter != NULL: this fiber timed out.
 *   - Remove the timed-out waiter: its outcome is TIMED_OUT.
 *   - Every other waiter of the same generation is released BROKEN.
 *   - Set b->broken = true (stays until reset()).
 *   - Reset arrived_count=0, generation++ — only if the generation is still
 *     the one the waiter arrived in (a round may have completed, and a new
 *     generation begun, while this timer was on its way).
 * If handle->waiter == NULL: the round completed or the waiter was
 * cancelled; no-op.
 * Everything happens in one critical section. */
static void _nova_barrier_tlf_timer_cb(uv_timer_t* h) {
    NovaBarrierTLFHandle* handle = (NovaBarrierTLFHandle*)h->data;
    Nova_Barrier* b = (Nova_Barrier*)handle->barrier;
    NOVA_DWAKE(dw);
    nova_park_mutex_lock(&b->mu);
    NovaBarrierWaiter* w = (NovaBarrierWaiter*)handle->waiter;
    if (w != NULL) {
        nova_int gen = w->my_gen;
        mco_coro* co = w->co;
        /* Timer won the race — this fiber timed out. */
        _nova_barrier_dequeue(b, w);
        w->outcome = NOVA_WAIT_TIMED_OUT;
        handle->waiter = NULL;
        /* Break the barrier permanently (until reset()). */
        b->broken = true;
        if (b->generation == gen) {
            b->arrived_count = 0;
            b->generation++;
        }
        /* Wake the timed-out fiber, then every party still waiting for that
         * round: broken. Both deferred, dispatched after the unlock. */
        _nova_dwake_add(&dw, co);
        _nova_barrier_release_gen(b, gen, NOVA_WAIT_BROKEN, &dw);
    }
    NOVA_DWAKE_EXIT(b, &dw, nova_park_mutex_unlock(&b->mu));
    uv_close((uv_handle_t*)h, _nova_barrier_tlf_close_cb);
}

/* ── The fiber wait ────────────────────────────────────────────────
 *
 * The caller holds b->mu with `w` linked; the first park releases it.
 * Returns when the wait has one outcome:
 *  - READY / BROKEN / TIMED_OUT — the waker wrote it under b->mu. A waiter
 *    of a round that completed but is not released yet (wait_with_action is
 *    running its action) unlinks itself here: its place was spent by the
 *    round, nothing is rolled back.
 *  - the fiber's cancel is observable and nothing was handed over — the
 *    fiber takes its record back under b->mu (unlink, place in the round,
 *    timer) and throws CANCEL here.
 *  - linked, outcome WAITING, nothing to observe — the wake carried nothing
 *    (a cancel under the mask, a stale token): the fiber parks again, and
 *    parks until its waker comes.
 * Same resume rule as nova_sync_wait_handoff, plus the first branch: the
 * barrier leaves a completed round linked for the duration of its action. */
static void _nova_barrier_wait_park(Nova_Barrier* b, NovaBarrierWaiter* w) {
    NovaSyncHandoff _h = { b, w, &b->mu, _nova_barrier_handoff_linked,
                           _nova_barrier_handoff_unlink, _nova_barrier_handoff_retire,
                           w->scope, w->slot, 0 };
    _h.mark = nova_sched_wait_mark(_h.scope, _h.slot);
    for (;;) {
        nova_sched_park_with_unlock_or_ready(_h.scope, _h.slot,
                                             _nova_handoff_unlock_mu, _h.mu,
                                             _nova_handoff_cancel_ready, &_h);
        nova_park_mutex_lock(&b->mu);
        if (w->outcome != NOVA_WAIT_WAITING) {
            if (_nova_barrier_handoff_linked(b, w)) _nova_barrier_dequeue(b, w);
            nova_park_mutex_unlock(&b->mu);
            return;
        }
        if (_nova_handoff_cancel_ready(&_h)) {
            _nova_barrier_handoff_unlink(b, w, NULL);
            _nova_barrier_handoff_retire(b, w, NULL);
            nova_park_mutex_unlock(&b->mu);
            nova_sync_throw_wait_cancel(&_h);
            /* unreachable */
        }
        /* Still waiting. The park releases the lock. */
    }
}

/* Fill a stack waiter for the calling fiber. Under b->mu. */
static void _nova_barrier_waiter_init(NovaBarrierWaiter* w, Nova_Barrier* b,
                                      nova_int my_index) {
    w->co         = mco_running();
    w->scope      = _nova_active_scope;
    w->slot       = _nova_active_slot;
    w->my_index   = my_index;
    w->my_gen     = b->generation;
    w->outcome    = NOVA_WAIT_WAITING;
    w->tlf_handle = NULL;
}

/* The broken-check shared by the three entries. Under b->mu; returns with
 * b->mu released and throws when the barrier is broken. */
static inline void _nova_barrier_check_not_broken(Nova_Barrier* b, const char* where) {
    if (!b->broken) return;
    char msg[128];
    snprintf(msg, sizeof(msg), "Barrier.%s(): barrier is broken (call reset() to repair)", where);
    nova_park_mutex_unlock(&b->mu);
    Nova_Fail_fail(nova_str_from_cstr(msg));
    nova_throw(nova_str_from_cstr(msg));
}

/* A caller that is not a fiber polls the round: at most NOVA_WAIT_POLL_SPINS
 * attempts back to back, then the OS thread sleeps between attempts. Returns
 * the outcome (READY, BROKEN; TIMED_OUT when the deadline passes —
 * deadline_ns < 0: no deadline). b->mu free on return. */
static int _nova_barrier_poll(Nova_Barrier* b, nova_int my_gen, int64_t deadline_ns) {
    for (int attempt = 0;; attempt++) {
        _nova_wait_thread_sleep(_nova_wait_poll_pause(attempt, deadline_ns < 0 ? -1 : deadline_ns - time_monotonic_ns()));
        nova_park_mutex_lock(&b->mu);
        if (b->generation != my_gen) {
            nova_park_mutex_unlock(&b->mu);
            return NOVA_WAIT_READY;
        }
        if (b->broken) {
            nova_park_mutex_unlock(&b->mu);
            return NOVA_WAIT_BROKEN;
        }
        nova_park_mutex_unlock(&b->mu);
        if (deadline_ns >= 0 && time_monotonic_ns() >= deadline_ns) return NOVA_WAIT_TIMED_OUT;
    }
}

/* ── wait() -> int ───────────────────────────────────────────────── */

static inline nova_int Nova_Barrier_method_wait(Nova_Barrier* b) {
    nova_park_mutex_lock(&b->mu);
    /* Unconditional broken-check (fires Dev AND Release). */
    _nova_barrier_check_not_broken(b, "wait");
    b->arrived_count++;
    nova_int my_index = b->arrived_count - 1;

    if (b->arrived_count == b->parties_total) {
        /* Last arrival — complete the round and wake everyone: under
         * b->mu, dispatched after its release. */
        NOVA_DWAKE(dw);
        _nova_barrier_complete_and_release(b, &dw);
        NOVA_DWAKE_EXIT(b, &dw, nova_park_mutex_unlock(&b->mu));
        return my_index;
    }

    if (_nova_active_slot < 0) {
        /* Not a fiber: nothing to park, nobody holds a pointer to wake — poll the round. */
        nova_int my_gen = b->generation;
        nova_park_mutex_unlock(&b->mu);
        int outcome = _nova_barrier_poll(b, my_gen, -1);
        if (outcome == NOVA_WAIT_BROKEN) {
            Nova_Fail_fail(nova_str_from_cstr("Barrier.wait(): barrier is broken"));
            nova_throw(nova_str_from_cstr("Barrier.wait(): barrier is broken"));
        }
        return my_index;
    }

    /* Fiber path: register as waiter and park atomically with mutex release. */
    NovaBarrierWaiter w;
    _nova_barrier_waiter_init(&w, b, my_index);
    _nova_barrier_enqueue(b, &w);
    _nova_barrier_wait_park(b, &w);

    /* Resumed with one outcome. */
    if (w.outcome != NOVA_WAIT_READY) {
        Nova_Fail_fail(nova_str_from_cstr("Barrier.wait(): barrier was reset or timed out by another party"));
        nova_throw(nova_str_from_cstr("Barrier.wait(): barrier was reset or timed out by another party"));
    }
    return my_index;
}

/* ── wait_with_action(action fn() -> ()) -> int ─────────────────── */
/*
 * Identical to wait() except: the last-arrival fiber executes `action`
 * AFTER completing the round and BEFORE releasing the other waiters.
 *
 * This ensures:
 *   1. action cannot deadlock by calling barrier methods (mutex is released).
 *   2. Other waiters see the effect of action before they proceed.
 *
 * action: void* cast to NovaClosBase* — fn() -> () closure.
 *
 * If the action fails, the round it completed is broken: the waiters it
 * was about to wake get outcome BROKEN (they throw, as after a timeout) and
 * the barrier stays broken until reset(). Before, a failing action unwound
 * between the detach and the wake and left them parked for good.
 *
 * While the action runs, the round's records are linked and READY: a party
 * that the cancel fan-out wakes in that time returns its index (readiness
 * beats cancel) and unlinks itself, so the release below walks only records
 * that are still linked.
 */
static inline nova_int Nova_Barrier_method_wait_with_action(Nova_Barrier* b, void* action) {
    nova_park_mutex_lock(&b->mu);
    _nova_barrier_check_not_broken(b, "wait_with_action");
    b->arrived_count++;
    nova_int my_index = b->arrived_count - 1;

    if (b->arrived_count == b->parties_total) {
        /* Last arrival — complete round, execute action, then release. */
        nova_int gen = b->generation;
        _nova_barrier_complete_round(b);
        nova_park_mutex_unlock(&b->mu);
        if (action != NULL) {
            NovaClosBase* clos = (NovaClosBase*)action;
            /* Same panic capture as Once.call_once: with a user Fail
             * handler installed, a throw inside the action bypasses
             * NOVA_TRY; it is disabled for the call and re-thrown
             * through it once the waiters are awake. */
            NovaVtable_Fail* _ba_saved_fail = _nova_handler_Fail;
            _nova_handler_Fail = NULL;
            NovaBodyInterrupt _ba_interrupt;
            _nova_body_interrupt_mark(&_ba_interrupt);
            NovaFailFrame _ba_frame;
            nova_bool     _ba_panicked = false;
            nova_bool     _ba_cut = false;   /* action returned, its wait was interrupted */
            nova_bool     _ba_cancel = false; /* the action left by the CANCEL of its scope */
            void*         _ba_reason = NULL;
            nova_str      _ba_msg;
            if (NOVA_TRY(_ba_frame)) {
                ((nova_unit(*)(void*))clos->fn)(clos->env);
                nova_fail_pop();
                /* A cancel cuts the action short without a throw (No.2146):
                 * the round it completed is not whole. Same rule as the
                 * Once body (sync_primitives.h); the CANCEL of the fiber
                 * that ran the action is delivered by its owning frame. */
                _ba_cut = _nova_body_interrupted(&_ba_interrupt);
            } else {
                _ba_panicked = true;
                _ba_msg = NOVA_CATCH(_ba_frame); /* catch: pops frame + returns msg */
                /* Rule V5 (section 16.1): the wait of a cancelled scope leaves
                 * the action by a CANCEL throw when it runs in a fiber that does
                 * not own the block (nova_sched.h, nova_sched_wait_cancelled).
                 * It lands here like a panic -- and it is not one: the round is
                 * broken either way (the action did not finish), and the last
                 * arrival must unwind by the CANCEL, not by a Fail. Same rule as
                 * the Once body (sync_primitives.h, Nova_Once_method_call_once).
                 * Carrier: barrier_action_cancel_kind.nv. */
                if (NOVA_CATCH_KIND(_ba_frame) == NOVA_THROW_CANCEL) {
                    _ba_cancel = true;
                    _ba_reason = NOVA_CATCH_REASON(_ba_frame);
                }
            }
            _nova_handler_Fail = _ba_saved_fail;
            if (_ba_panicked || _ba_cut) {
                /* The round is not whole: break the barrier, break the round. */
                nova_park_mutex_lock(&b->mu);
                b->broken = true;
                NOVA_DWAKE(_ba_dw);
                _nova_barrier_release_gen(b, gen, NOVA_WAIT_BROKEN, &_ba_dw);
                NOVA_DWAKE_EXIT(b, &_ba_dw, nova_park_mutex_unlock(&b->mu));
                if (_ba_cut) return my_index;   /* the owning frame delivers CANCEL */
                /* The last arrival leaves by the same CANCEL, with the scope's
                 * reason. */
                if (_ba_cancel) nova_throw_cancel_reason(_ba_msg, _ba_reason);
                Nova_Fail_fail(_ba_msg);
                nova_throw(_ba_msg);
            }
        }
        nova_park_mutex_lock(&b->mu);
        NOVA_DWAKE(dw);
        _nova_barrier_release_gen(b, gen, NOVA_WAIT_READY, &dw);
        NOVA_DWAKE_EXIT(b, &dw, nova_park_mutex_unlock(&b->mu));
        return my_index;
    }

    if (_nova_active_slot < 0) {
        /* Not a fiber: poll the round (see Nova_Barrier_method_wait). */
        nova_int my_gen = b->generation;
        nova_park_mutex_unlock(&b->mu);
        int outcome = _nova_barrier_poll(b, my_gen, -1);
        if (outcome == NOVA_WAIT_BROKEN) {
            Nova_Fail_fail(nova_str_from_cstr("Barrier.wait_with_action(): barrier is broken"));
            nova_throw(nova_str_from_cstr("Barrier.wait_with_action(): barrier is broken"));
        }
        return my_index;
    }

    NovaBarrierWaiter w;
    _nova_barrier_waiter_init(&w, b, my_index);
    _nova_barrier_enqueue(b, &w);
    _nova_barrier_wait_park(b, &w);
    if (w.outcome != NOVA_WAIT_READY) {
        Nova_Fail_fail(nova_str_from_cstr("Barrier.wait_with_action(): barrier was reset or timed out"));
        nova_throw(nova_str_from_cstr("Barrier.wait_with_action(): barrier was reset or timed out"));
    }
    return my_index;
}

/* ── wait_for(timeout Duration) -> Option[int] ───────────────────── */
/*
 * Like wait() but with a timeout. Returns:
 *   Option.Some(arrival_index) — barrier completed normally within timeout.
 *   Option.None — timeout expired OR barrier already broken.
 *
 * Timeout semantics: if this fiber times out, the timer callback breaks the
 * barrier (b->broken=true) and wakes ALL other waiters of the round with
 * outcome BROKEN. Those waiters' wait() / wait_with_action() will panic on
 * return. This matches Java CyclicBarrier.await(time, unit) semantics: one
 * timeout → all wake broken.
 *
 * timeout: Nova_Duration* cast to void*; first field is int64_t nanos.
 */
static inline NovaOpt_nova_int Nova_Barrier_method_wait_for(Nova_Barrier* b, void* timeout) {
    int64_t nanos = *(int64_t*)timeout;
    if (nanos <= 0) {
        /* Non-blocking: nothing to wait for with zero/negative timeout. */
        return nova_make_Option_None();
    }

    nova_park_mutex_lock(&b->mu);
    if (b->broken) {
        nova_park_mutex_unlock(&b->mu);
        return nova_make_Option_None();  /* broken → caller may check is_broken() */
    }
    b->arrived_count++;
    nova_int my_index = b->arrived_count - 1;

    if (b->arrived_count == b->parties_total) {
        /* Last arrival — complete normally: the waiters are woken under
         * b->mu, dispatched after its release. */
        NOVA_DWAKE(dw);
        _nova_barrier_complete_and_release(b, &dw);
        NOVA_DWAKE_EXIT(b, &dw, nova_park_mutex_unlock(&b->mu));
        return nova_make_Option_Some(my_index);
    }

    if (_nova_active_slot < 0) {
        /* Not a fiber: poll the round until the deadline. Leaving without
         * the round (timeout, broken), it gives its place back under b->mu:
         * the place was taken on entry, and a round must not wait for it. */
        nova_int my_gen = b->generation;
        nova_park_mutex_unlock(&b->mu);
        int outcome = _nova_barrier_poll(b, my_gen, time_monotonic_ns() + nanos);
        if (outcome != NOVA_WAIT_READY) {
            nova_park_mutex_lock(&b->mu);
            if (b->generation == my_gen && b->arrived_count > 0) b->arrived_count--;
            nova_park_mutex_unlock(&b->mu);
            return nova_make_Option_None();
        }
        return nova_make_Option_Some(my_index);
    }

    /* Fiber path: arm libuv timer + enqueue timed waiter. */
    uint64_t delay_ms = (uint64_t)((nanos + 999999LL) / 1000000LL);
    if (delay_ms == 0) delay_ms = 1;

    NovaBarrierTLFHandle* handle = (NovaBarrierTLFHandle*)malloc(sizeof(NovaBarrierTLFHandle));
    if (!handle) {
        /* malloc failed: undo arrived_count and bail without parking. */
        b->arrived_count--;
        nova_park_mutex_unlock(&b->mu);
        fprintf(stderr, "nova: Barrier.wait_for: malloc failed\n");
        return nova_make_Option_None();
    }
    handle->barrier    = (void*)b;
    handle->timer.data = handle;

    /* Stack waiter (valid until fiber returns from this function). */
    NovaBarrierWaiter w;
    _nova_barrier_waiter_init(&w, b, my_index);
    w.tlf_handle = handle;
    handle->waiter = &w;

    _nova_barrier_enqueue(b, &w);

    int rc = uv_timer_init(nova_current_loop(), &handle->timer);
    if (rc != 0) {
        /* No timer: no wait. Give the place back, under b->mu, before leaving. */
        _nova_barrier_dequeue(b, &w);
        b->arrived_count--;
        nova_park_mutex_unlock(&b->mu);
        free(handle);
        return nova_make_Option_None();
    }
    rc = nova_timer_start_rel(&handle->timer, _nova_barrier_tlf_timer_cb, delay_ms);
    if (rc != 0) {
        _nova_barrier_dequeue(b, &w);
        b->arrived_count--;
        nova_park_mutex_unlock(&b->mu);
        uv_close((uv_handle_t*)&handle->timer, _nova_barrier_tlf_close_cb);
        return nova_make_Option_None();
    }

    _nova_barrier_wait_park(b, &w);
    /* One outcome: READY (the round completed), TIMED_OUT (the timer fired
     * for this fiber), BROKEN (another timeout, reset(), a failed action). */
    return w.outcome == NOVA_WAIT_READY
        ? nova_make_Option_Some(my_index)
        : nova_make_Option_None();
}

/* ── is_broken() -> bool ─────────────────────────────────────────── */

static inline nova_bool Nova_Barrier_method_is_broken(const Nova_Barrier* b) {
    /* Acquire-load: observability without mutex (best-effort). */
    return (nova_bool)__atomic_load_n((const bool*)&b->broken, __ATOMIC_ACQUIRE);
}

/* ── reset() ─────────────────────────────────────────────────────── */
/*
 * Force-reset: break every current waiter (outcome BROKEN) and wake it,
 * reset arrived_count=0, generation++, broken=false. After reset() the
 * barrier is ready for a fresh generation. Waiters woken by reset() will
 * panic (their wait() / wait_with_action() sees BROKEN).
 */
static inline nova_unit Nova_Barrier_method_reset(Nova_Barrier* b) {
    NOVA_DWAKE(dw);
    nova_park_mutex_lock(&b->mu);
    /* Break and wake everyone linked: the current round, and a completed
     * round whose action is still running. The woken are dispatched after
     * the unlock -- they come back for b->mu (see _nova_barrier_wait_park). */
    _nova_barrier_break_all(b, &dw);
    /* Reset state: clear broken, reset counters, increment generation. */
    b->arrived_count = 0;
    b->generation++;
    b->broken = false;  /* clear for fresh use */
    NOVA_DWAKE_EXIT(b, &dw, nova_park_mutex_unlock(&b->mu));
    return NOVA_UNIT;
}

#endif /* NOVA_RT_SYNC_BARRIER_H */
