/* SPDX-License-Identifier: MIT OR Apache-2.0
 *
 * sync_condvar.h — Nova_Condvar: fiber-aware condition variable.
 * Plan 103.4 (D170 §Ф.4): Condvar tied to Mutex (M10).
 *
 * MUST be included AFTER Nova_Mutex and Nova_ReentrantMutex are declared
 * (i.e., from sync_primitives.h after those definitions).
 *
 * ── Design ─────────────────────────────────────────────────────────────
 *
 *  wait(m): register waiter in cv's FIFO list (under cv->mu), then park
 *    fiber while holding cv->mu. The combined deferred-unlock callback
 *    releases BOTH cv->mu AND the user mutex atomically after yield
 *    (Plan 44.5 Layer 5). This eliminates the lost-wakeup race where
 *    notify could fire between cv->mu release and park.
 *
 *  wait_for(m, timeout): same + libuv timer (Plan 22). Timer armed
 *    inside cv->mu critical section before park. Timer fires →
 *    dequeue waiter, write its outcome TIMED_OUT, wake by pointer. notify fires first →
 *    dequeue waiter, nullify tlf_handle->waiter (timer becomes no-op).
 *    Returns WaitResult.Notified | WaitResult.TimedOut after re-acquiring m.
 *
 *  wait_until(m, pred): predicate loop — calls wait_Mutex until pred
 *    returns true. C implementation accepts NovaClosBase* for fn()->bool
 *    closure (Plan 103.4 §Ф.4, same pattern as Once.call_once).
 *
 *  notify_one(): dequeue FIFO head, wake its fiber.
 *  notify_all(): dequeue all, wake all fibers (FIFO order).
 *
 * ── Waiting rules (docs/dev/mn-coding-conventions.md §16, Vela rework) ──
 *
 *  Wake by pointer (В2). A waiter record carries its fiber (mco_coro*).
 *  notify_one() / notify_all() and the timer callback take the record off
 *  the list under cv->mu and wake the fiber by that pointer, inside the
 *  same critical section, as the last access to the record: while the
 *  record is linked its fiber cannot leave (it leaves only by taking
 *  cv->mu), and after the wake the record is not touched again.
 *
 *  One outcome per wait (В6). The record has ONE outcome word, written
 *  under cv->mu. The notifier writes NOTIFIED, the timer TIMED_OUT, each
 *  with the dequeue. The fiber itself writes INTERRUPTED when it takes its
 *  own still-linked record back because its cancel is observable. The
 *  RESULT of the wait follows the word and nothing else.
 *
 *  The point where the outcome is settled (В6, section 16.1: readiness
 *  wins). A Condvar wait is one operation with two halves: the notifier
 *  takes the record off the list, and the waiter takes the caller's mutex
 *  back. The operation is over only when the waiter HOLDS that mutex
 *  again; a NOTIFIED or TIMED_OUT written by the notifier or the timer is
 *  a CANDIDATE for the outcome until then. The word is settled at that one
 *  point, by the waiter, after its re-acquire:
 *    - the fiber's scope is cancelled and the cancel is not masked: the
 *      outcome is INTERRUPTED whatever the candidate was. The cancel came
 *      before the operation was over, so it wins.
 *    - otherwise the candidate is the outcome: NOTIFIED / TIMED_OUT is
 *      returned as it is.
 *  INTERRUPTED -- the settled one, or the fiber's own still-linked record
 *  taken back -- throws the CANCEL HERE, from the kernel: the frame that
 *  called the wait does not run its next line. Under the cancel mask
 *  nothing is thrown; the note stays for the frame that owns the cleanup.
 *  Carriers: condvar_notified_before_cancel (both orders),
 *  mutex_cancel_mask_handoff (notified, queued for the re-acquire, then
 *  cancelled: CANCEL).
 *  Timeout against cancel is the same word. The re-acquire of the caller's
 *  mutex runs under the mask, so the CANCEL cannot land in the middle of it.
 *
 *  Bounded waiting for cv->mu (В4). A fiber that needs cv->mu — to enqueue,
 *  or to take its record back after the wait — retries a bounded number
 *  of times (NOVA_CONDVAR_LOCK_ATTEMPTS, at most NOVA_CONDVAR_LOCK_BUDGET_NS)
 *  and then PARKS for NOVA_CONDVAR_LOCK_PARK_MS before trying again: it
 *  does not spin on the word. The park is the ordinary fiber sleep: the
 *  worker is released, the fiber is reachable by its cancel (the spin it
 *  replaces had no safepoint). Nobody is woken by this wait: cv->mu has no
 *  queue of its own, a parked fiber returns by its tick. With the scope
 *  cancelled the fiber is on its way out (CANCEL, see above) and takes the
 *  lock without parking.
 *
 *  Not a fiber (В4). A caller without a coroutine has nothing to park and
 *  no pointer anyone could wake: wait_for() sleeps the OS thread until the
 *  deadline and returns TimedOut.
 *
 * ── Lost-wakeup prevention ──────────────────────────────────────────────
 *  park_with_unlock sets parked[slot]=true BEFORE yielding (Plan 44.5).
 *  By holding cv->mu until AFTER parked[slot]=true (via deferred callback),
 *  notify cannot dequeue+wake the fiber while parked[slot] is false.
 *  Without this, notify fires as a no-op and the fiber parks forever.
 *
 * ── Spurious wakeup ─────────────────────────────────────────────────────
 *  A wake that carries nothing (a bare wake of the cancel fan-out, a stale
 *  token) does not return: the waiter finds its record still linked with
 *  outcome WAITING and parks again (_nova_condvar_wait_park). wait()
 *  returns with a handoff (NOTIFIED), and that is a hint, not a proof of
 *  the predicate: wrap it in a predicate loop, use wait_until(m, pred).
 *
 * ── ReentrantMutex interaction ──────────────────────────────────────────
 *  wait(rm): saves lock_count, releases ALL levels (count→0), re-acquires
 *  as count=1 on wake. Java-pitfall-aware: does NOT restore original count.
 *  emit_c.rs emits W_REENTRANT_CONDVAR_RECOMMEND when ReentrantMutex used.
 *
 * ── Preconditions ───────────────────────────────────────────────────────
 *  mutex must be locked before calling wait() / wait_for().
 *  Unconditional runtime panic if not (fires in Dev AND Release — Plan 103.3 pattern).
 */

#ifndef NOVA_RT_SYNC_CONDVAR_H
#define NOVA_RT_SYNC_CONDVAR_H

#include <stdio.h>    /* fprintf — malloc-failure diagnostics */
#include <stdlib.h>   /* abort/malloc/free — NovaCondvarTLFHandle (raw-malloc'd, not GC-managed) */
#include "timer_start.h"

/* ── WaitResult (Plan 103.4, D170) ──────────────────────────────────────
 *
 * Return type for Condvar.wait_for().
 *   Notified = 0  — woken by notify_one() or notify_all()
 *   TimedOut  = 1 — timeout expired without notification
 *
 * Tag values coordinated with emit_c.rs (RUNTIME_DEFINED_TYPES "WaitResult").
 * Declared with named-typedef pattern (same as Nova_OnceState in Plan 103.5)
 * to avoid conflict with emit_c.rs forward-decl path. */

typedef enum {
    NOVA_TAG_WaitResult_Notified = 0,
    NOVA_TAG_WaitResult_TimedOut = 1,
} Nova_WaitResult_Tag;

typedef struct Nova_WaitResult Nova_WaitResult;
struct Nova_WaitResult {
    Nova_WaitResult_Tag tag;
};

static inline Nova_WaitResult* nova_make_WaitResult_Notified(void) {
    Nova_WaitResult* r = (Nova_WaitResult*)nova_alloc(sizeof(Nova_WaitResult));
    r->tag = NOVA_TAG_WaitResult_Notified;
    return r;
}
static inline Nova_WaitResult* nova_make_WaitResult_TimedOut(void) {
    Nova_WaitResult* r = (Nova_WaitResult*)nova_alloc(sizeof(Nova_WaitResult));
    r->tag = NOVA_TAG_WaitResult_TimedOut;
    return r;
}

/* ── Condvar TLF handle (wait_for timer state) ──────────────────────────
 *
 * Same lifecycle pattern as NovaMutexTLFHandle (Plan 103.3):
 *   - Allocated on heap (malloc) in wait_for() before park.
 *   - timer.data = handle (uv_timer callback uses this).
 *   - handle->waiter set to NULL by notify path so timer_cb becomes no-op.
 *   - Freed by close_cb (called from uv_close in timer_cb). */

typedef struct {
    uv_timer_t  timer;    /* embedded; must be first (timer.data = handle) */
    void*       condvar;  /* Nova_Condvar* — forward-compatible (struct below) */
    void*       waiter;   /* NovaCondvarWaiter* or NULL */
} NovaCondvarTLFHandle;

static void _nova_condvar_tlf_close_cb(uv_handle_t* h) {
    free(h->data);   /* free NovaCondvarTLFHandle (raw malloc) */
}

/* ── Condvar waiter ──────────────────────────────────────────────────────
 *
 * Stack-allocated (valid while fiber is in wait/wait_for).
 * Protected by cv->mu when accessing/modifying the list. */

typedef struct NovaCondvarWaiter {
    mco_coro*                 co;       /* the waiting fiber: woken by this pointer */
    NovaFiberQueue*           scope;    /* park address (scope, slot) of the fiber */
    int                       slot;
    struct NovaCondvarWaiter* next;
    struct NovaCondvarWaiter* prev;
    int                       outcome;  /* NOVA_WAIT_*; WAITING <=> linked; written under cv->mu */
    NovaCondvarTLFHandle*     tlf_handle;   /* NULL for plain wait() waiters */
} NovaCondvarWaiter;

/* ── Condvar struct ──────────────────────────────────────────────────────
 *
 * FIFO waiter queue (Plan 103.3 M6 consistency).
 * Nova_Condvar allocated uncollectable (same GC-race fix as Nova_Mutex). */

typedef struct {
    nova_park_mutex_t       mu;    /* guards head/tail waiter list */
    NovaCondvarWaiter* head;
    NovaCondvarWaiter* tail;
} Nova_Condvar;

/* Forward-declare timer callback (defined after Nova_Condvar and its deps). */
static void _nova_condvar_tlf_timer_cb(uv_timer_t* h);

/* ── Constructor ─────────────────────────────────────────────────────── */

static inline Nova_Condvar* Nova_Condvar_static_new(void) {
    /* Uncollectable for same GC-race reason as Nova_Mutex (Plan 103.3):
     * Boehm may miss the pointer on the main thread stack during M:N
     * worker materialization, causing premature collection. */
    Nova_Condvar* cv = (Nova_Condvar*)nova_alloc_uncollectable(sizeof(Nova_Condvar));
    nova_park_mutex_init(&cv->mu);
    cv->head = NULL;
    cv->tail = NULL;
    return cv;
}

/* Caller holds cv->mu, and `w` is linked. The record leaves the list; its
 * timer, if any, becomes a no-op (the timer may retain its handle after the
 * waiter exits). The caller writes the outcome. */
static inline void _nova_condvar_dequeue_locked(Nova_Condvar* cv, NovaCondvarWaiter* w) {
    if (w->prev) w->prev->next = w->next; else cv->head = w->next;
    if (w->next) w->next->prev = w->prev; else cv->tail = w->prev;
    w->outcome = NOVA_WAIT_INTERRUPTED;
    if (w->tlf_handle) w->tlf_handle->waiter = NULL;
}

/* ── cv->mu: a fiber waits for it with a bound, then parks ───────────────
 *
 * nova_park_mutex_t is a word: its lock spins on it (with OS yields) for as
 * long as it is held. Every other holder of cv->mu holds it for a short
 * queue operation, but a preempted holder holds it for a whole time slice,
 * and a fiber spinning on the word sits on its worker with no safepoint: a
 * cancel cannot reach it (the observed hang of nvchan, Condvar.wait and the
 * re-acquire of cv->mu). So a fiber retries NOVA_CONDVAR_LOCK_ATTEMPTS
 * times, at most NOVA_CONDVAR_LOCK_BUDGET_NS, and then parks for
 * NOVA_CONDVAR_LOCK_PARK_MS (the ordinary fiber sleep) before it retries.
 *
 * The word is compared-and-swapped here and not through
 * nova_park_mutex_lock: that one has no bounded form. Every Tier-1
 * toolchain takes the word (MSVC gets the builtins from
 * nova_msvc_compat.h, sync.h); only the sync.h fallback, a toolchain with
 * no word at all, keeps the plain lock. A toolchain that cannot take the
 * word must not reach the loop below: it would retry for good. */
#define NOVA_CONDVAR_LOCK_ATTEMPTS  4096
#define NOVA_CONDVAR_LOCK_BUDGET_NS 20000LL   /* 20 us */
#define NOVA_CONDVAR_LOCK_PARK_MS   1

#if defined(__GNUC__) || defined(__clang__) || defined(_MSC_VER)
  #define NOVA_CONDVAR_HAS_WORD 1
static inline nova_bool _nova_condvar_mu_take(Nova_Condvar* cv) {
    int32_t expected = 0;
    return (nova_bool)__atomic_compare_exchange_n(&cv->mu.v, &expected, 1, true,
                                                  __ATOMIC_ACQUIRE, __ATOMIC_RELAXED);
}
#else
  #define NOVA_CONDVAR_HAS_WORD 0
static inline nova_bool _nova_condvar_mu_take(Nova_Condvar* cv) {
    (void)cv;
    return false;
}
#endif

/* True when the running fiber can park: a coroutine with a reserved slot,
 * on a toolchain that has the word. Without the word the fiber takes the
 * plain lock like any thread (see _nova_condvar_lock). */
static inline nova_bool _nova_condvar_can_park(void) {
    return NOVA_CONDVAR_HAS_WORD &&
           mco_running() != NULL && _nova_active_scope && _nova_active_slot >= 0;
}

static void _nova_condvar_lock(Nova_Condvar* cv) {
    if (!_nova_condvar_can_park()) {
        nova_park_mutex_lock(&cv->mu);
        return;
    }
    int64_t start = 0;
    for (int attempt = 0;; attempt++) {
        if (_nova_condvar_mu_take(cv)) return;
        if (attempt == 0) start = time_monotonic_ns();
        if (attempt + 1 < NOVA_CONDVAR_LOCK_ATTEMPTS &&
            time_monotonic_ns() - start < NOVA_CONDVAR_LOCK_BUDGET_NS) {
            continue;
        }
        /* The bound is spent. A cancelled fiber is on its way out: take the
         * lock as anyone does. Otherwise park for a tick, then retry. */
        if (nova_sync_cancel_scope()) {
            nova_park_mutex_lock(&cv->mu);
            return;
        }
        time_sleep_ms(NOVA_CONDVAR_LOCK_PARK_MS);
        attempt = -1;
    }
}

/* ── Timer callback (fires when wait_for timeout expires) ────────────── */

static void _nova_condvar_tlf_timer_cb(uv_timer_t* h) {
    NovaCondvarTLFHandle* handle = (NovaCondvarTLFHandle*)h->data;
    Nova_Condvar* cv = (Nova_Condvar*)handle->condvar;
    _nova_condvar_lock(cv);
    NovaCondvarWaiter* w = (NovaCondvarWaiter*)handle->waiter;
    if (w != NULL) {
        /* Timer won the race: the waiter leaves the list with outcome
         * TIMED_OUT and its fiber is woken by pointer, all under cv->mu. */
        /* The wake is deferred: dispatched after the unlock. */
        NOVA_DWAKE(dw);
        mco_coro* co = w->co;
        _nova_condvar_dequeue_locked(cv, w);
        w->outcome = NOVA_WAIT_TIMED_OUT;
        _nova_dwake_add(&dw, co);
        NOVA_DWAKE_EXIT(cv, &dw, nova_park_mutex_unlock(&cv->mu));
    } else {
        nova_park_mutex_unlock(&cv->mu);
    }
    /* waiter == NULL: notify_one/all already took this waiter, or the
     * waiter left by itself -- no-op. */
    uv_close((uv_handle_t*)h, _nova_condvar_tlf_close_cb);
}

/* ── Combined park_with_unlock callbacks ─────────────────────────────────
 *
 * Plan 103.4 §Ф.4 lost-wakeup fix: hold cv->mu THROUGH park_with_unlock.
 * park_with_unlock (Plan 44.5 Layer 5):
 *   1. Sets parked[slot]=true.
 *   2. Stores callback in TLS.
 *   3. Calls mco_yield — control returns to scheduler.
 *   4. Scheduler calls callback AFTER yield (cv->mu still held at this point).
 *   5. Callback releases cv->mu + user mutex.
 *
 * This guarantees notify cannot dequeue + wake the fiber while
 * parked[slot]==false — eliminating the lost-wakeup race entirely. */

/* Context for combined Condvar-internal + Mutex unlock. */
typedef struct {
    Nova_Condvar* cv;      /* release cv->mu after yield */
    Nova_Mutex*   user_m;  /* release user mutex after yield */
} _CondvarWaitMuCtx;

/* Callback: release cv->mu then user Nova_Mutex. */
static void _condvar_unlock_both_mu_cb(void* ctx_ptr) {
    _CondvarWaitMuCtx* ctx = (_CondvarWaitMuCtx*)ctx_ptr;
    nova_park_mutex_unlock(&ctx->cv->mu);
    Nova_Mutex_method_unlock(ctx->user_m);
}

/* Context for combined Condvar-internal + ReentrantMutex full-release. */
typedef struct {
    Nova_Condvar*        cv;   /* release cv->mu after yield */
    Nova_ReentrantMutex* rm;   /* force-release ALL lock levels after yield */
} _CondvarWaitRMCtx;

/* Callback: release cv->mu then force-release ALL ReentrantMutex lock levels.
 * Design (Plan 103.4 §Ф.4): on wake, caller re-acquires as count=1.
 * Does NOT restore original lock_count (Java-pitfall-aware). */
static void _condvar_unlock_both_rm_cb(void* ctx_ptr) {
    _CondvarWaitRMCtx* ctx = (_CondvarWaitRMCtx*)ctx_ptr;
    nova_park_mutex_unlock(&ctx->cv->mu);
    Nova_ReentrantMutex* rm = ctx->rm;
    /* Force lock_count = 1 so the next Nova_ReentrantMutex_method_unlock
     * fully releases ownership (sets locked=false, wakes next waiter). */
    nova_park_mutex_lock(&rm->mu);
    rm->lock_count = 1;
    nova_park_mutex_unlock(&rm->mu);
    Nova_ReentrantMutex_method_unlock(rm);
}

/* A Condvar is a bare park. The owner-slot interrupt can wake it without
 * setting the ambient scope's cancel_requested flag. Keep the mark from
 * before enqueue, and check it again after publishing the park. */
typedef struct {
    NovaFiberQueue* scope;
    int slot;
    int mark;
} NovaCondvarCancel;

static inline NovaCondvarCancel _nova_condvar_cancel_mark(void) {
    NovaCondvarCancel cancel = { _nova_active_scope, _nova_active_slot, 0 };
    cancel.mark = nova_sched_wait_mark(cancel.scope, cancel.slot);
    return cancel;
}

static nova_bool _nova_condvar_cancel_ready(void* ctx) {
    NovaCondvarCancel* cancel = (NovaCondvarCancel*)ctx;
    if (nova_sync_cancel_scope()) return true;
    return nova_cancel_mask_load(mco_running()) == 0 &&
           nova_sched_wait_interrupted(cancel->scope, cancel->slot, cancel->mark);
}

/* The wait of a linked record: the same resume rule as
 * nova_sync_wait_handoff (sync_primitives.h), with the Condvar's own FIRST
 * park: cv->mu AND the caller's mutex are released by the scheduler after
 * that yield. A later park of the same wait releases cv->mu alone: the
 * caller's mutex was released once, and releasing it again would unlock a
 * mutex its waiter no longer holds -- or that another fiber holds by then.
 * The caller holds cv->mu with `w` linked; each park releases it.
 * Returns when the wait has one outcome:
 *  - NOTIFIED / TIMED_OUT -- the notifier or the timer wrote it under
 *    cv->mu together with the dequeue: the handoff.
 *  - INTERRUPTED -- the fiber's cancel is observable and nothing was
 *    handed over: it takes its own record back under cv->mu.
 *  - linked, WAITING, nothing to observe -- the wake carried nothing (a
 *    cancel under the mask, a stale token): the fiber parks again, and
 *    parks until its waker comes. Before the rework the wait returned from
 *    here as from a spurious wake, with its record gone; under the cancel
 *    mask, where the throw is deferred, the cleanup went on past a wait
 *    that never happened. Carriers: masked_cancel_condvar_wait_for
 *    (VIOLATION 1 in 10 of 10 on the base, 10 of 10 clean here) and
 *    condvar_empty_wake_reparks (a bare fiber_wake(): 10 of 10 against
 *    10 of 10). */
static int _nova_condvar_wait_park(Nova_Condvar* cv, NovaCondvarWaiter* w,
                                   void (*unlock_both)(void*), void* unlock_arg,
                                   const NovaCondvarCancel* cancel) {
    for (int first = 1;; first = 0) {
        nova_sched_park_with_unlock_or_ready(w->scope, w->slot,
                                             first ? unlock_both : _nova_handoff_unlock_mu,
                                             first ? unlock_arg : (void*)&cv->mu,
                                             _nova_condvar_cancel_ready, (void*)cancel);
        _nova_condvar_lock(cv);
        if (w->outcome != NOVA_WAIT_WAITING) {
            int outcome = w->outcome;
            nova_park_mutex_unlock(&cv->mu);
            return outcome;
        }
        if (_nova_condvar_cancel_ready((void*)cancel)) {
            _nova_condvar_dequeue_locked(cv, w);
            nova_park_mutex_unlock(&cv->mu);
            return NOVA_WAIT_INTERRUPTED;
        }
        /* Still linked, nothing to observe: wait on. The park releases
         * cv->mu. */
    }
}

/* The end of a wait with its outcome word. A result that was handed over
 * (NOTIFIED / TIMED_OUT) is returned as it is: readiness wins over the
 * cancel, which stays on the scope for the next suspend point. Only an
 * INTERRUPTED wait throws, here in the kernel: the frame that called the
 * wait does not get to run its next line. */
/* The one point where the outcome is settled: the waiter holds cv->mu no
 * more and the caller's mutex again. The cancel is read HERE and not
 * after: with it observable the wait was interrupted before it was over. */
static inline int _nova_condvar_settle(const NovaCondvarCancel* cancel, int outcome) {
    (void)cancel;
    if (nova_sync_cancel_scope()) return NOVA_WAIT_INTERRUPTED;
    return outcome;
}

static inline void _nova_condvar_finish(const NovaCondvarCancel* cancel, int outcome) {
    if (outcome != NOVA_WAIT_INTERRUPTED) return;
    /* The wait was ended by the cancel and returns by its contract (the
     * mask, or the slot alone): count it for a body a primitive runs on this
     * fiber's behalf (nova_sched_interrupt_count, nova_sched.h). */
    nova_sched_interrupt_count_next();
    NovaFiberQueue* scope = nova_sync_cancel_scope();
    if (scope) nova_sync_throw_cancel(scope);
    /* Shielded by the cancel mask, or cancelled at the slot alone: the
     * CANCEL is a note for the frame that owns the interrupted block (the
     * cleanup of a consume value), to be delivered at the next suspend
     * point. A channel wait is the exception that still throws from the
     * wait itself (No.2159, channels.h). */
    if (!nova_sched_wait_interrupted(cancel->scope, cancel->slot, cancel->mark)) return;
    if (nova_cancel_mask_load(mco_running()) != 0) return;
    nova_throw_cancel_reason(nova_str_from_cstr("scope cancelled"), NULL);
    /* unreachable */
}

/* ── wait(m mut Mutex) ────────────────────────────────────────────────── */

static inline nova_unit Nova_Condvar_method_wait_Mutex(Nova_Condvar* cv,
                                                        Nova_Mutex* m) {
    /* Precondition: m must be locked (Plan 103.4 §«Discovery 103.5»:
     * unconditional check — fires in Dev AND Release). */
    if (!Nova_Mutex_method_is_locked(m)) {
        Nova_Fail_fail(nova_str_from_cstr(
            "Condvar.wait(): mutex not locked — "
            "caller must hold mutex before calling wait()"));
        nova_throw(nova_str_from_cstr(
            "Condvar.wait(): mutex not locked — "
            "caller must hold mutex before calling wait()"));
    }

    /* Register self as FIFO waiter (under cv->mu). */
    NovaCondvarCancel cancel = _nova_condvar_cancel_mark();
    NovaCondvarWaiter w;
    w.co         = mco_running();
    w.scope      = cancel.scope;
    w.slot       = cancel.slot;
    w.next       = NULL;
    w.outcome    = NOVA_WAIT_WAITING;
    w.tlf_handle = NULL;

    _nova_condvar_lock(cv);
    w.prev = cv->tail;
    if (cv->tail) cv->tail->next = &w;
    else          cv->head = &w;
    cv->tail = &w;

    /* Hold cv->mu through park (lost-wakeup fix, Plan 103.4 §Ф.4):
     * Combined callback releases cv->mu AND user mutex atomically after yield.
     * notify_one/all cannot dequeue+wake this fiber while parked[slot]==false
     * because they must lock cv->mu first (which we still hold). */
    _CondvarWaitMuCtx both_ctx = { cv, m };
    int outcome = _nova_condvar_wait_park(cv, &w, _condvar_unlock_both_mu_cb, &both_ctx, &cancel);
    /* Restore the caller's ownership before its cleanup observes CANCEL. */
    mco_coro* co = mco_running();
    nova_cancel_mask_inc(co);
    Nova_Mutex_method_lock(m);
    nova_cancel_mask_dec(co);
    outcome = _nova_condvar_settle(&cancel, outcome);
    _nova_condvar_finish(&cancel, outcome);
    return NOVA_UNIT;
}

/* ── wait(m mut ReentrantMutex) — ReentrantMutex overload ───────────────
 *
 * Releases ENTIRE recursive lock count (→0); re-acquires as count=1.
 * Design: intentionally does NOT restore original lock_count on wake.
 * Java-pitfall-aware (Plan 103.4 §Ф.4).
 * emit_c.rs emits W_REENTRANT_CONDVAR_RECOMMEND for calls with this type. */

static inline nova_unit Nova_Condvar_method_wait_ReentrantMutex(
        Nova_Condvar* cv, Nova_ReentrantMutex* rm) {
    /* Precondition: rm locked by current fiber. */
    nova_park_mutex_lock(&rm->mu);
    bool owned = rm->locked && (rm->owner_coro == mco_running());
    nova_park_mutex_unlock(&rm->mu);
    if (!owned) {
        Nova_Fail_fail(nova_str_from_cstr(
            "Condvar.wait(): ReentrantMutex not locked by current fiber — "
            "caller must hold ReentrantMutex before calling wait()"));
        nova_throw(nova_str_from_cstr(
            "Condvar.wait(): ReentrantMutex not locked by current fiber — "
            "caller must hold ReentrantMutex before calling wait()"));
    }

    /* Register self as FIFO waiter. */
    NovaCondvarCancel cancel = _nova_condvar_cancel_mark();
    NovaCondvarWaiter w;
    w.co         = mco_running();
    w.scope      = cancel.scope;
    w.slot       = cancel.slot;
    w.next       = NULL;
    w.outcome    = NOVA_WAIT_WAITING;
    w.tlf_handle = NULL;

    _nova_condvar_lock(cv);
    w.prev = cv->tail;
    if (cv->tail) cv->tail->next = &w;
    else          cv->head = &w;
    cv->tail = &w;

    /* Hold cv->mu through park — combined callback releases cv->mu AND rm
     * (all lock levels). Context lives on fiber's stack, valid while suspended. */
    _CondvarWaitRMCtx both_ctx = { cv, rm };
    int outcome = _nova_condvar_wait_park(cv, &w, _condvar_unlock_both_rm_cb, &both_ctx, &cancel);
    /* Restore the caller's ownership before its cleanup observes CANCEL. */
    mco_coro* co = mco_running();
    nova_cancel_mask_inc(co);
    Nova_ReentrantMutex_method_lock(rm);
    nova_cancel_mask_dec(co);
    outcome = _nova_condvar_settle(&cancel, outcome);
    _nova_condvar_finish(&cancel, outcome);
    return NOVA_UNIT;
}

/* ── wait_for(m mut Mutex, timeout Duration) → WaitResult ───────────────
 *
 * Same as wait_Mutex() but arms a libuv timer for timeout.
 * Timer is armed INSIDE cv->mu critical section (before park) to prevent
 * lost-wakeup: notify cannot fire between enqueue and park.
 * Race: notify vs timer resolved by handle->waiter NULL-check.
 * In all cases (Notified or TimedOut), re-acquires m before returning. The
 * outcome is the one word the timer or the notifier wrote under cv->mu. */

static inline Nova_WaitResult* Nova_Condvar_method_wait_for(
        Nova_Condvar* cv, Nova_Mutex* m, void* timeout) {
    /* timeout is Nova_Duration* — first field is int64_t nanos. */
    int64_t nanos = *(int64_t*)timeout;

    /* Precondition: m locked (unconditional). */
    if (!Nova_Mutex_method_is_locked(m)) {
        Nova_Fail_fail(nova_str_from_cstr(
            "Condvar.wait_for(): mutex not locked — "
            "caller must hold mutex before calling wait_for()"));
        nova_throw(nova_str_from_cstr(
            "Condvar.wait_for(): mutex not locked — "
            "caller must hold mutex before calling wait_for()"));
    }

    /* Zero/negative timeout: non-blocking check. Release and re-acquire m. */
    if (nanos <= 0) {
        Nova_Mutex_method_unlock(m);
        Nova_Mutex_method_lock(m);
        return nova_make_WaitResult_TimedOut();
    }

    if (_nova_active_slot < 0) {
        /* Not a fiber: no coroutine to park, no record to notify. The OS
         * thread sleeps out the deadline (it does not spin); nobody can
         * notify it. */
        Nova_Mutex_method_unlock(m);
        _nova_wait_thread_sleep(nanos);
        Nova_Mutex_method_lock(m);
        return nova_make_WaitResult_TimedOut();
    }

    uint64_t delay_ms = (uint64_t)((nanos + 999999LL) / 1000000LL);
    if (delay_ms == 0) delay_ms = 1;

    /* Allocate TLF handle on heap (freed by close_cb). */
    NovaCondvarTLFHandle* handle =
        (NovaCondvarTLFHandle*)malloc(sizeof(NovaCondvarTLFHandle));
    if (!handle) {
        fprintf(stderr, "nova: Condvar.wait_for: malloc failed\n");
        abort();
    }
    handle->condvar    = (void*)cv;
    handle->timer.data = handle;

    /* Stack waiter (valid until fiber returns from this function). */
    NovaCondvarCancel cancel = _nova_condvar_cancel_mark();
    NovaCondvarWaiter w;
    w.co         = mco_running();
    w.scope      = cancel.scope;
    w.slot       = cancel.slot;
    w.outcome    = NOVA_WAIT_WAITING;
    w.tlf_handle = handle;
    handle->waiter = &w;

    /* Hold cv->mu for enqueue + timer arm + through park.
     * Lost-wakeup fix (Plan 103.4 §Ф.4): notify and timer_cb both lock
     * cv->mu before dequeuing — they cannot fire while we hold it.
     * uv_timer_init/start are non-blocking registration calls, safe under lock. */
    _nova_condvar_lock(cv);
    w.next = NULL;
    w.prev = cv->tail;
    if (cv->tail) cv->tail->next = &w;
    else          cv->head = &w;
    cv->tail = &w;

    /* Arm timer (inside cv->mu — prevents race with immediate timeout). */
    int rc = uv_timer_init(nova_current_loop(), &handle->timer);
    if (rc != 0) {
        /* Timer init failed — dequeue waiter under cv->mu and return TimedOut. */
        _nova_condvar_dequeue_locked(cv, &w);
        nova_park_mutex_unlock(&cv->mu);
        free(handle);
        /* The caller never released m: the park would have. Re-locking a
         * non-reentrant mutex its owner holds queued the fiber behind
         * itself for good (registry 221.1 №TBD). */
        return nova_make_WaitResult_TimedOut();
    }
    rc = nova_timer_start_rel(&handle->timer, _nova_condvar_tlf_timer_cb, delay_ms);
    if (rc != 0) {
        _nova_condvar_dequeue_locked(cv, &w);
        nova_park_mutex_unlock(&cv->mu);
        uv_close((uv_handle_t*)&handle->timer, _nova_condvar_tlf_close_cb);
        /* Same as above: m is still held by the caller. */
        return nova_make_WaitResult_TimedOut();
    }

    /* Park atomically — combined callback releases cv->mu AND user mutex. */
    _CondvarWaitMuCtx both_ctx = { cv, m };
    int outcome = _nova_condvar_wait_park(cv, &w, _condvar_unlock_both_mu_cb, &both_ctx, &cancel);
    /* Restore the caller's ownership before its cleanup observes CANCEL. */
    mco_coro* co = mco_running();
    nova_cancel_mask_inc(co);
    Nova_Mutex_method_lock(m);
    nova_cancel_mask_dec(co);
    outcome = _nova_condvar_settle(&cancel, outcome);
    _nova_condvar_finish(&cancel, outcome);
    /* One outcome: the timer's word, or the notifier's. */
    return outcome == NOVA_WAIT_TIMED_OUT
        ? nova_make_WaitResult_TimedOut()
        : nova_make_WaitResult_Notified();
}

/* ── wait_until(m mut Mutex, predicate fn()->bool) ──────────────────────
 *
 * Predicate loop: calls wait_Mutex() in a loop until pred() returns true.
 * Handles spurious wakeup automatically.
 *
 * Plan 103.4 §Ф.4: pred is a fn()->bool closure (NovaClosBase layout).
 * C calling convention: NovaClosBase = { void* fn; void* env }.
 * Call: ((nova_bool(*)(void*))(pred->fn))(pred->env).
 *
 * Same closure pattern as Once.call_once (NovaClosBase*, Plan 103.5). */

static inline nova_unit Nova_Condvar_method_wait_until(
        Nova_Condvar* cv, Nova_Mutex* m, NovaClosBase* pred) {
    while (!((nova_bool (*)(void*))(pred->fn))(pred->env)) {
        Nova_Condvar_method_wait_Mutex(cv, m);
    }
    return NOVA_UNIT;
}

/* ── notify_one() ────────────────────────────────────────────────────── */

static inline nova_unit Nova_Condvar_method_notify_one(Nova_Condvar* cv) {
    _nova_condvar_lock(cv);
    NovaCondvarWaiter* w = cv->head;
    NOVA_DWAKE(dw);
    if (w != NULL) {
        /* Dequeue FIFO head (fair: oldest waiter woken first) and win its
         * wake under cv->mu -- the wake is the last access of the record.
         * The notifier usually holds the user mutex too, and the woken
         * fiber comes back for that one: it is dispatched only after
         * cv->mu is released, not from under it (Go sync/mutex.go: the
         * sudog is readied after the semaphore's lock). */
        mco_coro* co = w->co;
        _nova_condvar_dequeue_locked(cv, w);
        w->outcome = NOVA_WAIT_NOTIFIED;
        _nova_dwake_add(&dw, co);
    }
    NOVA_DWAKE_EXIT(cv, &dw, nova_park_mutex_unlock(&cv->mu));
    return NOVA_UNIT;
}

/* ── notify_all() ───────────────────────────────────────────────────── */

static inline nova_unit Nova_Condvar_method_notify_all(Nova_Condvar* cv) {
    _nova_condvar_lock(cv);
    NOVA_DWAKE(dw);
    /* Each waiter is dequeued, given its outcome and its wake won by pointer
     * under the lock. Cancellation may independently wake a waiter, so a
     * detached list of stack entries cannot be walked after releasing
     * cv->mu -- the batch keeps the pointers a WON wake holds in place.
     * Dispatched after the unlock. */
    while (cv->head) {
        NovaCondvarWaiter* w = cv->head;
        mco_coro* co = w->co;
        _nova_condvar_dequeue_locked(cv, w);
        w->outcome = NOVA_WAIT_NOTIFIED;
        _nova_dwake_add(&dw, co);
    }
    NOVA_DWAKE_EXIT(cv, &dw, nova_park_mutex_unlock(&cv->mu));
    return NOVA_UNIT;
}

#endif /* NOVA_RT_SYNC_CONDVAR_H */
