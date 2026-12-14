// SPDX-License-Identifier: MIT OR Apache-2.0
#ifndef NOVA_RT_CHANNELS_H
#define NOVA_RT_CHANNELS_H

/* Plan 21 (D91): capability-split Channel API — ChanWriter[T] / ChanReader[T].
 *
 * Replaces D79 Go-style (one Nova_Channel* with send+recv). Breaking change.
 *
 * Design decisions (Plan 21):
 *   A1. WaiterList heap-allocated — safe under M:N (Plan 23).
 *   A2. stop_cb returns NOVA_STOP_SYNC — channel cancel is synchronous.
 *   A3. _nova_active_scope / _nova_active_slot thread-locals from fibers.h.
 *   A4. Nova_ChannelPair struct for tuple-return from nova_channel_new().
 *   A5. Full-buffer send parks (no busy-yield) — R7 Plan 22 enforced.
 *
 * Included from nova_rt.h after fibers.h (provides _nova_active_scope,
 * _nova_active_slot, NovaStopMode, NovaFiberQueue) and effects.h
 * (provides nova_throw, nova_str_from_cstr). sched.h included after
 * channels.h so forward-declare nova_sched_* here via includes only.
 * Actually sched.h comes after channels.h in nova_rt.h — see order:
 *   array.h → effects.h → fibers.h → channels.h → eventloop.h → sched.h
 * Therefore channels.h must NOT call sched API directly in static inlines
 * that are defined here. Solution: move blocking recv/send to channels.c,
 * OR reorder includes.
 *
 * РЕШЕНИЕ: nova_rt.h переставляем channels.h ПОСЛЕ sched.h.
 * channels.h включается последним (после sched.h), все deps доступны.
 */

#include "alloc.h"
#include "timer_start.h"
#include <stdint.h>
#include <stdbool.h>
#include <stdio.h>    /* fprintf — diagnostics (Nova_Time_after, timer metrics, select_park) */
#include <stdlib.h>   /* abort/getenv/atexit/malloc/free — Nova_Time_after TLF, timer metrics */
#include <string.h>   /* memset — clear recycled select result storage */
/* Plan 44.1 Ф.3-extended: alloca для shuffle order array без VLA
 * (MSVC не поддерживает VLA, но alloca есть на всех toolchain'ах). */
#ifdef _MSC_VER
  #include <malloc.h>
#else
  #include <alloca.h>
#endif

#ifdef __cplusplus
extern "C" {
#endif

/* ── Wait node (wait rule В2, mn-coding-conventions.md §16) ─────────
 *
 * The waiter's own record of who is waiting: a fiber that is about to park
 * publishes its coroutine pointer into the primitive's node; the waker
 * wakes by THAT pointer, never by (scope, slot) -- a slot can name a fiber
 * that already left, a node cannot. Shared by every I/O substrate of the
 * runtime that parks on a libuv completion (net.c, process.c, fs.c).
 *
 * Protocol, lock-free (the owner is a coroutines pointer, claimed by CAS):
 *   waiter:   publish()  -- before the op is issued / the predicate is
 *                           re-read; SEQ_CST.
 *             retract()  -- on EVERY exit after the park; exchange.
 *   waker:    wake()     -- AFTER publishing the completion the waiter's
 *                           predicate reads. Loads the pointer, CASes the
 *                           node back to empty; only the claimant calls
 *                           nova_goready, on the pointer it loaded.
 *
 * Why it is safe to ready that pointer: the claim succeeded, so the fiber
 * had not retracted; a fiber retracts before it leaves its wait, and it
 * leaves its wait before it can finish. So the coroutine is alive: not yet
 * parked (nova_goready latches READY on it and the predicate path returns
 * it at once), or parked (nova_goready's single-winner election). A fiber
 * that already left finds the node empty and nobody readies it -- the class
 * of a callback readying a record the waiter dropped (registry 221.1
 * c03a38c85, CountDownLatch).
 *
 * Why a completion is never lost (Dekker, both stores SEQ_CST): the waker
 * publishes `done`, then claims; the waiter publishes the node, then
 * re-reads its predicate (nova_sched_park_until re-checks after the slot
 * mark). If the claim fails, the waiter had already retracted, and it only
 * retracts after a predicate read that let it return.
 *
 * One waiter per node at a time: an op's node is published by the fiber
 * that owns the op for the length of one wait. */
typedef struct NovaIoWaitNode {
    mco_coro* volatile waiter;
} NovaIoWaitNode;

static inline void nova_wait_publish(NovaIoWaitNode* n) {
    __atomic_store_n(&n->waiter, mco_running(), __ATOMIC_SEQ_CST);
}

static inline void nova_wait_retract(NovaIoWaitNode* n) {
    __atomic_exchange_n(&n->waiter, (mco_coro*)NULL, __ATOMIC_SEQ_CST);
}

/* Transfer the wake obligation to the caller. */
static inline mco_coro* nova_wait_claim(NovaIoWaitNode* n) {
    mco_coro* co = __atomic_load_n(&n->waiter, __ATOMIC_ACQUIRE);
    while (co) {
        mco_coro* expected = co;
        if (__atomic_compare_exchange_n(&n->waiter, &expected, (mco_coro*)NULL,
                                        false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
            return co;
        }
        co = expected;  /* re-published by the next waiter of the same op */
    }
    return NULL;
}

/* Returns 1 when this call claimed the node and readied its fiber. */
static inline int nova_wait_wake(NovaIoWaitNode* n) {
    mco_coro* co = nova_wait_claim(n);
    if (!co) return 0;
    nova_goready(co);
    return 1;
}

/* ── Forward declarations ──────────────────────────────────────── */

typedef struct Nova_ChannelState Nova_ChannelState;
typedef struct BaseWaiter        BaseWaiter;
typedef struct ChannelWaiter     ChannelWaiter;
typedef struct SelectWaiter      SelectWaiter;

/* ── BaseWaiter — common prefix (Plan 44.1 R2 C1) ─────────────────
 *
 * Shared between ChannelWaiter (single park/wake) and SelectWaiter
 * (select arm registration). Replaces the cast-pun pattern of Plan 31
 * with explicit composition — strict-aliasing safe under -O3 + LTO.
 *
 * Fields:
 *   scope/slot     — scheduler park identity.
 *   channel        — back-pointer for unlink; NULL = unlinked.
 *   is_recv        — true = recv-waiter, false = send-waiter.
 *   send_val       — value to commit (send-waiter only). Sender при park
 *                    устанавливает; wake send helper читает и кладёт в
 *                    buffer (или прямо доставляет recv-waiter'у).
 *   recv_val       — value carrier (recv-waiter only). Wake recv helper
 *                    direct-writes value сюда (Plan 44.1 R1 B1 direct-copy);
 *                    reader после park читает field и возвращает caller'у.
 *
 *                    Plan 44.1 R8-6 fix (2026-05-13): раньше recv использовал
 *                    `send_val` field как carrier — type-pun работал только
 *                    пока T=nova_int mono-typed. Теперь поля разделены —
 *                    semantically чисто, и T-generic refactor (Plan 21+)
 *                    меняет тип обоих полей одинаково (или сменит на
 *                    `void* slot + size` для variable-size T).
 *   next/prev      — doubly-linked list (Plan 44.1 T2; O(1) unlink).
 *   fired          — Plan 44.1 R1 A6 + R2 B2: selectdone CAS. 0 = waiter
 *                    still owns the slot; 1 = winner CAS'd this waiter.
 *                    For ChannelWaiter (single waiter) fired is also CAS'd
 *                    so wake-loop has a single unified protocol.
 *   cancelled      — Plan 44.1 R2 C2: stop_cb lock-free path. stop_cb sets
 *                    this WITHOUT acquiring channel mutex; wake helpers
 *                    skip cancelled waiters during iteration. Lazy unlink
 *                    at next-wake or select-park exit.
 */
struct BaseWaiter {
    NovaFiberQueue*    scope;
    int                slot;
    /* Wait rule В2 (mn-coding-conventions.md §16): the waiting fiber itself,
     * THE wait node of a channel. Written by the waiter under the channel
     * lock, BEFORE it is linked; read by a waker under that same lock, which
     * readies it by pointer (nova_goready) and never by (scope, slot). The
     * record is reachable only while it is linked, it is unlinked only
     * under the lock, and the waiter takes the lock before it leaves its
     * wait on every path -- so a waker holding the lock readies a fiber that
     * has not left: not yet parked (nova_goready latches READY; the bare
     * park returns it at once and the loop under the lock re-checks), or
     * parked (nova_goready's single-winner election). A CANCELLED record is
     * never readied: its fiber is released by the cancel walk that stamped
     * it, and it takes itself off the list when it resumes. */
    mco_coro*          co;
    Nova_ChannelState* channel;
    bool               is_recv;
    nova_int           send_val;  /* send-waiter: value to commit */
    nova_int           recv_val;  /* recv-waiter: wake helper writes here */
    BaseWaiter*        next;
    BaseWaiter*        prev;
    nova_atomic_int    fired;
    nova_atomic_bool   cancelled;
    /* Wait rule В6, the lone guarded arm: a peek waiter is registered to
     * be TOLD that the channel changed, never to receive a value. The wake
     * helpers mark it `fired` and leave it in the list without a hand-off
     * (for a peek waiter `fired` means «look again», not «a value arrived»)
     * and go on looking for a waiter that takes the value. Set by
     * nova_chan_reader_wait_ready / nova_chan_writer_wait_ready only; every
     * other site initialises it to false. */
    bool               peek;
};

/* ChannelWaiter — for plain recv/send park. Identical layout to BaseWaiter. */
struct ChannelWaiter {
    BaseWaiter base;
};

/* SelectWaiter — for select-arm registration. BaseWaiter prefix + arm-only.
 *
 * On wake, channel writes the recv'd value into `base.recv_val` (Plan 44.1
 * R1 B1 direct-copy). select_park reads `waiters[which].base.recv_val`
 * after fired check.
 *
 * Plan 44.1 R8-6 (2026-05-13): use separate recv_val field вместо type-pun
 * через send_val — semantically чище для T-generic refactor (Plan 21+).
 */
struct SelectWaiter {
    BaseWaiter base;
    int        arm_idx;
};

/* ── Channel state (hidden from Nova code) ─────────────────────── */

/* Plan 44.1 R2 C5 (false sharing prevention): fields grouped by access
 * pattern, padded between groups. Single-threaded cost: +128 bytes per
 * channel. Under M:N saves 100-1000× contention vs unpadded layout
 * (crossbeam benchmarks, Zen4 16-core).
 *
 * Group A (mostly read; cold writes on close):
 *   mu, closed, on_select_lost, cleanup_data
 * Group B (under-lock state; mutated on every send/recv):
 *   buf, cap, head, count, recv_waiters, send_waiters
 * Group C (refcount; contended on close path):
 *   writer_count, reader_closed
 */
struct Nova_ChannelState {
    /* ── Group A: mostly read + cold writes ── */
    nova_park_mutex_t      mu;
    nova_atomic_bool  closed;        /* Plan 44.1 R1 A2: fast-path read без lock; under-lock re-check */
    /* Plan 44.1 Ф.2 B7: optional cleanup hook fired when this channel
     * loses a select race (другая arm выиграла, эта не нужна).
     * Используется Time.after для отмены неиспользованного uv_timer'а.
     * NULL для обычных каналов — без overhead. */
    void           (*on_select_lost)(Nova_ChannelState*);
    void*             cleanup_data;

    _Alignas(NOVA_CACHELINE_SIZE) char _pad_ab[1];

    /* ── Group B: under-lock state ── */
    nova_int*         buf;
    int64_t           cap;
    int64_t           head;
    int64_t           count;
    BaseWaiter*       recv_waiters;  /* doubly-linked; head insert */
    BaseWaiter*       send_waiters;  /* doubly-linked; head insert */

    _Alignas(NOVA_CACHELINE_SIZE) char _pad_bc[1];

    /* ── Group C: refcounts (contended on close) ── */
    nova_atomic_int   writer_count;  /* Plan 44.1 R1 A1: Release-dec + Acquire-fence-on-zero */
    nova_atomic_bool  reader_closed; /* Plan 44.1 R1 B2: symmetric reader-side close */
};

/* ── try_recv / try_send result (three-way, matches Rust TryRecvError) ── */

/* NOVA_CHAN_TRY_OK     — value transferred
 * NOVA_CHAN_TRY_EMPTY  — buffer empty/full, channel still open (transient)
 * NOVA_CHAN_TRY_CLOSED — channel closed, no more data will arrive
 * Nova code uses rx.is_closed() to distinguish EMPTY from CLOSED after None. */
typedef enum { NOVA_CHAN_TRY_OK = 0, NOVA_CHAN_TRY_EMPTY = 1, NOVA_CHAN_TRY_CLOSED = 2 } NovaChanTryTag;
typedef struct { NovaChanTryTag tag; nova_int value; } NovaChanTryResult;

/* ── Capability wrappers ───────────────────────────────────────── */

/* writer_closed: per-writer flag so double-close() is idempotent per handle,
 * preventing writer_count underflow when one clone is closed twice. */
typedef struct { Nova_ChannelState* state; bool writer_closed; } Nova_ChanWriter;
typedef struct { Nova_ChannelState* state; } Nova_ChanReader;

/* Factory return type (A4). */
typedef struct { Nova_ChanWriter* tx; Nova_ChanReader* rx; } Nova_ChannelPair;

/* ── WaiterList helpers ────────────────────────────────────────── */

/* Plan 44.1 T2: O(1) doubly-linked unlink. Caller MUST hold channel mu. */
static inline void _nova_waiter_unlink_locked(BaseWaiter* w) {
    if (!w->channel) return;  /* already unlinked */
    Nova_ChannelState* st = w->channel;
    BaseWaiter** head = w->is_recv ? &st->recv_waiters : &st->send_waiters;
    if (w->prev) {
        w->prev->next = w->next;
    } else {
        *head = w->next;  /* w was head */
    }
    if (w->next) {
        w->next->prev = w->prev;
    }
    w->next = NULL;
    w->prev = NULL;
    w->channel = NULL;
}

/* Plan 44.1 T2: O(1) doubly-linked head insert. Caller MUST hold channel mu. */
static inline void _nova_waiter_insert_locked(BaseWaiter* w) {
    Nova_ChannelState* st = w->channel;
    BaseWaiter** head = w->is_recv ? &st->recv_waiters : &st->send_waiters;
    w->prev = NULL;
    w->next = *head;
    if (*head) (*head)->prev = w;
    *head = w;
}

/* Plan 44.1 R2 C2: stop_cb lock-free contract.
 *
 * stop_cb runs from scheduler context при cancel_scope cancellation.
 * It MUST NOT acquire channel mutex (potential deadlock if scheduler
 * holds another lock). Instead it sets an atomic `cancelled` flag;
 * wake helpers iterating the waiter list skip cancelled entries (lazy
 * unlink at next wake or at select_park exit).
 *
 * Wait rule В5: cancellation is a FLAG, not an action. The stop callback
 * publishes `cancelled` and nothing else: the caller (the cancel walk in
 * nova_sched.h -- nova_sched_cancel_all_pending, nova_sched_cancel_pending_slot,
 * nova_runtime_cancel_worker_fibers) is the one site that readies the fiber,
 * through the slot the waiter marked for exactly that walk; the woken waiter
 * then takes itself off the list under the lock and undoes its entry. This
 * callback never touches the list: it runs without the channel lock, and a
 * wake from here was a second site of the same wake by (scope, slot). */
static NovaStopMode _nova_channel_waiter_stop_cb(void* handle) {
    BaseWaiter* w = (BaseWaiter*)handle;
    nova_abool_store(&w->cancelled, true);
    return NOVA_STOP_SYNC;
}

/* Ready a linked waiter by pointer (wait rule В2). Caller MUST hold the
 * channel lock (that is what makes the record alive, see BaseWaiter.co).
 * A cancelled waiter is not readied here: the cancel walk that stamped it
 * is the one site that releases its fiber (wait rule В5), and a second
 * readier would race the waiter's own unlink. The wake helpers on the
 * transfer path already skip cancelled records before they get here. */
static inline void _nova_channel_ready_waiter(BaseWaiter* w) {
    if (!nova_abool_load(&w->cancelled)) nova_goready(w->co);
}

/* Helper to release channel mutex from nova_sched_park_with_unlock callback. */
static inline void _nova_unlock_mutex_cb(void* arg) {
    nova_park_mutex_unlock((nova_park_mutex_t*)arg);
}

/* ── Factory ───────────────────────────────────────────────────── */

static inline Nova_ChannelPair nova_channel_new(int64_t capacity) {
    /* Plan 44.1 B9: validate before any allocation — no leak on throw. */
    if (capacity <= 0) {
        nova_throw(nova_str_from_cstr("Channel.new: capacity must be >= 1"));
    }
    Nova_ChannelState* st = (Nova_ChannelState*)nova_alloc(sizeof(Nova_ChannelState));
    nova_park_mutex_init(&st->mu);
    st->buf          = (nova_int*)nova_alloc((size_t)capacity * sizeof(nova_int));
    st->cap          = capacity;
    st->head         = 0;
    st->count        = 0;
    nova_abool_init(&st->closed, false);
    nova_aint_init(&st->writer_count, 1);
    nova_abool_init(&st->reader_closed, false);  /* Plan 44.1 R1 B2 */
    st->recv_waiters = NULL;
    st->send_waiters = NULL;
    st->on_select_lost = NULL;
    st->cleanup_data   = NULL;
    Nova_ChanWriter* tx = (Nova_ChanWriter*)nova_alloc(sizeof(Nova_ChanWriter));
    Nova_ChanReader* rx = (Nova_ChanReader*)nova_alloc(sizeof(Nova_ChanReader));
    tx->state         = st;
    tx->writer_closed = false;
    rx->state         = st;
    return (Nova_ChannelPair){ .tx = tx, .rx = rx };
}

/* ── Internal wake helpers ─────────────────────────────────────── */

/* Plan 44.1 R2 B2: unified selectdone wake protocol.
 *
 * Walk recv_waiters head→tail. For each waiter:
 *   - skip if cancelled (lazy unlink at next opportunity).
 *   - CAS fired: 0→1. First successful CAS wins.
 *     • Direct-copy value into winner's stack (Plan 44.1 R1 B1).
 *     • Unlink, wake fiber, return.
 *   - On CAS failure (waiter already fired by another wake / scope cancel):
 *     unlink it lazily and continue.
 *
 * Returns 1 if a value was handed off (caller decrements count); 0 if
 * no eligible waiter (caller pushes into buffer normally).
 *
 * Caller MUST hold channel mu. */
static inline int _nova_channel_wake_recv_with_value(Nova_ChannelState* st,
                                                      nova_int value) {
    BaseWaiter* w = st->recv_waiters;
    while (w) {
        BaseWaiter* next = w->next;
        /* Lazy unlink of cancelled waiters. */
        if (nova_abool_load(&w->cancelled)) {
            _nova_waiter_unlink_locked(w);
            w = next;
            continue;
        }
        int32_t expected = 0;
        if (nova_aint_cas_weak_release(&w->fired, &expected, 1)) {
            /* Won the CAS. Plan 44.1 R8-6: direct-copy value в recv_val
             * field (раньше через send_val type-pun — semantically dirty
             * для T-generic refactor). A peek waiter (BaseWaiter.peek)
             * takes nothing: it stays in the list and the value is still
             * looked up a receiver for. */
            bool peek = w->peek;
            if (!peek) {
                w->recv_val = value;
                _nova_waiter_unlink_locked(w);
            }
            nova_goready(w->co);   /* by pointer, under the lock that owns the list */
            if (!peek) return 1;
            w = next;
            continue;
        }
        /* CAS failed: another wake already claimed this waiter. Lazy unlink
         * (it's now considered dead). */
        _nova_waiter_unlink_locked(w);
        w = next;
    }
    return 0;
}

/* Wake first eligible send-waiter and commit its value into buffer.
 * Caller MUST hold channel mu. Returns 1 if a send-waiter was promoted
 * into the buffer (i.e. count was incremented + sender woken). */
static inline int _nova_channel_wake_send(Nova_ChannelState* st) {
    BaseWaiter* w = st->send_waiters;
    while (w) {
        BaseWaiter* next = w->next;
        if (nova_abool_load(&w->cancelled)) {
            _nova_waiter_unlink_locked(w);
            w = next;
            continue;
        }
        int32_t expected = 0;
        if (nova_aint_cas_weak_release(&w->fired, &expected, 1)) {
            /* Won the CAS — promote waiter's send_val into buffer. A peek
             * waiter (BaseWaiter.peek) is only told that room appeared:
             * nothing is promoted and it stays in the list. */
            bool peek = w->peek;
            if (!peek) {
                int64_t tail = (st->head + st->count) % st->cap;
                st->buf[tail] = w->send_val;
                st->count++;
                _nova_waiter_unlink_locked(w);
            }
            nova_goready(w->co);   /* by pointer, under the lock that owns the list */
            if (!peek) return 1;
            w = next;
            continue;
        }
        _nova_waiter_unlink_locked(w);
        w = next;
    }
    return 0;
}

/* ── Receiver ──────────────────────────────────────────────────── */

/* Plan 44.1 R1 A2: fast-path is_closed read without lock; full state check
 * MUST be performed under lock (TOCTOU re-check protocol).
 *
 * Plan 173.1 [M-chan-spurious-wake-retry] (2026-07-09): the whole body is a
 * RETRY loop. A parked recv-waiter can be woken SPURIOUSLY (leftover wake on
 * the scope/slot, preempt-path wakes — R3-7 explicitly allows them; the
 * select path already re-checks via try_immediate). The pre-fix tail returned
 * `None` on a spurious wake over an OPEN-but-empty channel — the consumer
 * treated it as «closed» and stopped, truncating parallel-for collection
 * under armed M:N (surfaced at N≥1000 in plan83_* once the 173.1 channel
 * lowering made every parallel-for exercise this path). `None` is returned
 * ONLY when the channel is genuinely closed+empty; anything else loops. */
static inline NovaOpt_nova_int nova_chan_reader_recv(Nova_ChanReader* rx) {
    Nova_ChannelState* st = rx->state;
  for (;;) {
    /* Plan 44.1 audit round 5 (2026-05-12): fast-path closed check
     * symmetric с send fast-path (line ~466 nova_chan_writer_send).
     * Под bootstrap single-thread cheap; под M:N saves mutex roundtrip
     * на recv'е from closed-empty channel. Re-check под lock'ом для
     * TOCTOU correctness (A2). Go runtime/chan.go::chanrecv делает
     * аналогичный fast-path. */
    if (nova_abool_load(&st->closed)) {
        /* Closed flag set. Need lock to check count > 0 (data может быть
         * в буфере — closed не drains). Если count == 0 → return None. */
        nova_park_mutex_lock(&st->mu);
        if (st->count > 0) {
            nova_int v = st->buf[st->head];
            st->head = (st->head + 1) % st->cap;
            st->count--;
            (void)_nova_channel_wake_send(st);
            nova_park_mutex_unlock(&st->mu);
            return (NovaOpt_nova_int){ .tag = NOVA_TAG_Option_Some, .value = v };
        }
        nova_park_mutex_unlock(&st->mu);
        return (NovaOpt_nova_int){ .tag = NOVA_TAG_Option_None, .value = 0 };
    }

    nova_park_mutex_lock(&st->mu);

    /* Try take immediately under lock. */
    if (st->count > 0) {
        nova_int v = st->buf[st->head];
        st->head = (st->head + 1) % st->cap;
        st->count--;
        /* Promote a parked sender into the freed slot. */
        (void)_nova_channel_wake_send(st);
        nova_park_mutex_unlock(&st->mu);
        return (NovaOpt_nova_int){ .tag = NOVA_TAG_Option_Some, .value = v };
    }
    /* Re-check closed under lock (Plan 44.1 A2 TOCTOU). */
    if (nova_abool_load(&st->closed)) {
        nova_park_mutex_unlock(&st->mu);
        return (NovaOpt_nova_int){ .tag = NOVA_TAG_Option_None, .value = 0 };
    }

    /* Plan 44.1 audit R8-4 (2026-05-13): BaseWaiter ALLOCATED ON FIBER STACK
     * на Linux/macOS (D97 arena). Это Nova unique advantage над Go:
     * minicoro fixed fiber stacks → stack-pinned waiter лежит в slot,
     * виден GC через arena root, не аллоцируется через nova_alloc.
     * Go не может сделать это потому что goroutine stacks могут расти
     * (copy + remap), pointers могут стать invalid. Nova fibers не двигаются.
     *
     * Heap pressure win: 100k req/s ≈ 6.4 MB/s GC garbage saved.
     *
     * Windows: arena off (Plan 44.3 открытый), suspended fiber stacks НЕ
     * зарегистрированы как Boehm root → waiter на стеке невидим для
     * conservative scan. Под Windows остаёмся на nova_alloc (GC-managed). */
    NovaFiberQueue* sc = _nova_active_scope;
    int             sl = _nova_active_slot;
    if (!sc || sl < 0) {
        nova_park_mutex_unlock(&st->mu);
        nova_throw(nova_str_from_cstr("recv called outside fiber context"));
    }

#if (defined(__linux__) || defined(__APPLE__))
    /* Stack-allocated — arena GC root покрывает suspended fiber stacks. */
    BaseWaiter w_storage;
    BaseWaiter* w = &w_storage;
#else
    /* Windows: heap-allocated через GC — suspended fiber stack невидим
     * для Boehm conservative scan (calloc-путь, Plan 44.3 fundamentally
     * blocked by Windows TIB stack tracking). */
    BaseWaiter* w = (BaseWaiter*)nova_alloc(sizeof(BaseWaiter));
#endif
    w->scope    = sc;
    w->slot     = sl;
    w->co       = mco_running();   /* the wait node: this fiber, by pointer */
    w->channel  = st;
    w->is_recv  = true;
    w->send_val = 0;
    w->recv_val = 0;
    w->next     = NULL;
    w->prev     = NULL;
    w->peek     = false;
    nova_aint_init(&w->fired, 0);
    nova_abool_init(&w->cancelled, false);
    _nova_waiter_insert_locked(w);

    nova_sched_register_pending(sc, sl, w, _nova_channel_waiter_stop_cb);
    /* [221.1 #2050] register_pending interrupts the waiter itself when a
     * cancel was already waiting on this slot — our stop_cb is SYNC and a
     * wake finds nothing parked yet (parked_co is published inside the
     * park), so parking now would wait for a wake that already happened.
     * The waiter is cancelled: release the lock the park would have
     * released and fall through to the cancelled check below. */
    if (nova_abool_load(&w->cancelled)) {
        nova_park_mutex_unlock(&st->mu);
    } else {
    /* Plan 44.1 R2 C6: atomically transition to parked state + release lock. */
    nova_sched_park_with_unlock(sc, sl, _nova_unlock_mutex_cb, &st->mu);
    }
    nova_sched_unregister_pending(sc, sl);

    /* Plan 44.1 R3-7 + C2: re-acquire lock, check fired/cancelled, drain. */
    nova_park_mutex_lock(&st->mu);

    /* If cancel_scope cancelled us, throw. cancelled flag was set by
     * stop_cb without acquiring the lock; we observe it now.
     * Plan 49 Ф.2: kind=CANCEL + reason из scope (если bound token дал её),
     * чтобы supervised_run различил отмену от реальной ошибки.
     * Plan 221.1 №165: `sc` is `_nova_active_scope` at park time — the
     * OWNER's real ambient scope, not necessarily the `supervised(cancel:/
     * timeout:)` scope that lexically wraps a DIRECT (no `spawn`) `recv()`
     * call in its own body (D439: that scope is deliberately never made
     * `_nova_active_scope` for body-statement execution). Such a scope's
     * cancel/deadline reaches this waiter via a TARGETED single-slot wake
     * (nova_sched_cancel_pending_slot, fibers.h) that invokes THIS SAME
     * stop_cb — which already stamps `w->cancelled` (previously unread here:
     * only `sc->cancel_requested`, the wrong scope's flag, was checked).
     * Honoring `w->cancelled` too closes that gap without changing the
     * same-scope case at all (there `w->cancelled` and `sc->cancel_requested`
     * are always both true together — same stop_cb, same caller). */
    /* Wait rule В6 (one outcome per wait; readiness beats cancellation —
     * convention §16, owner's word pending in §16.1): `fired` is read
     * BEFORE the cancel check. A sender that won the CAS under this lock
     * already returned `true` for the value it copied into recv_val; a
     * cancel landing between that hand-off and our resume used to throw
     * CANCEL here and the value reached nobody (registry 221.1 №2159). */
    int32_t fired = nova_aint_load(&w->fired);
    if (!fired &&
        (nova_abool_load(&sc->cancel_requested) || nova_abool_load(&w->cancelled))) {
        if (w->channel) _nova_waiter_unlink_locked(w);
        nova_park_mutex_unlock(&st->mu);
        nova_throw_cancel_reason(
            nova_str_from_cstr("scope cancelled"),
            sc->cancel_reason_ptr);
    }

    /* Plan 44.1 R8-6: wake helper writes в recv_val (раньше через send_val). */
    if (fired) {
        nova_int v = w->recv_val;
        /* waiter already unlinked by wake helper */
        nova_park_mutex_unlock(&st->mu);
        return (NovaOpt_nova_int){ .tag = NOVA_TAG_Option_Some, .value = v };
    }

    /* Spurious wake or closed-side wake without value (channel closed). */
    if (w->channel) _nova_waiter_unlink_locked(w);
    /* Re-check closed for proper return value. */
    if (st->count > 0) {
        nova_int v = st->buf[st->head];
        st->head = (st->head + 1) % st->cap;
        st->count--;
        (void)_nova_channel_wake_send(st);
        nova_park_mutex_unlock(&st->mu);
        return (NovaOpt_nova_int){ .tag = NOVA_TAG_Option_Some, .value = v };
    }
    if (nova_abool_load(&st->closed)) {
        nova_park_mutex_unlock(&st->mu);
        return (NovaOpt_nova_int){ .tag = NOVA_TAG_Option_None, .value = 0 };
    }
    /* [M-chan-spurious-wake-retry]: open + empty + not fired = SPURIOUS wake
     * — loop back and re-park. Returning None here lied «closed» to the
     * consumer (see function header). */
    nova_park_mutex_unlock(&st->mu);
  }
}

/* Wait rule В6, the lone arm with a guard (owner's decision 2026-12-08,
 * awaits its D-block): over an OPEN channel the arm waits until it COULD
 * fire, and only then is its guard asked — and asked BEFORE anything is
 * taken. The first lowering took the value and asked after, so a disabled
 * arm lost it; the full SelectCtx path asks up front and a disabled lone
 * arm is «select: no enabled arm» at once.
 *
 * A peek waiter (BaseWaiter.peek) is parked on the channel: it is woken
 * when the channel changes and never receives a value, so a disabled arm
 * leaves every value where it is. Returns, with nothing taken:
 *   1 — a value is in the buffer (closed_only == 0 only);
 *   2 — the channel is closed (with closed_only == 1, whatever is buffered).
 * closed_only == 1 asks for nothing but the close: the guard has already
 * answered false, the arm can never fire, and the select ends only with
 * the close (rule 7 D94, the caller throws) or with a cancel. Each round
 * is ended by an event (a wake or a close); a round with nothing new parks
 * again — no spinning.
 *
 * A cancel outranks a channel that is merely ready: nothing was taken, so
 * nothing is lost, and the wait throws CANCEL (readiness beats cancellation
 * only for a value already handed over, as in recv). */
static inline int nova_chan_reader_wait_ready(Nova_ChanReader* rx, int closed_only) {
    Nova_ChannelState* st = rx->state;
  for (;;) {
    nova_park_mutex_lock(&st->mu);
    if (!closed_only && st->count > 0) {
        nova_park_mutex_unlock(&st->mu);
        return 1;
    }
    if (nova_abool_load(&st->closed)) {
        nova_park_mutex_unlock(&st->mu);
        return 2;
    }

    NovaFiberQueue* sc = _nova_active_scope;
    int             sl = _nova_active_slot;
    if (!sc || sl < 0) {
        nova_park_mutex_unlock(&st->mu);
        nova_throw(nova_str_from_cstr("select called outside fiber context"));
    }

#if (defined(__linux__) || defined(__APPLE__))
    /* Stack-allocated — arena GC root покрывает suspended fiber stacks
     * (the reasoning of nova_chan_reader_recv). */
    BaseWaiter w_storage;
    BaseWaiter* w = &w_storage;
#else
    BaseWaiter* w = (BaseWaiter*)nova_alloc(sizeof(BaseWaiter));
#endif
    w->scope    = sc;
    w->slot     = sl;
    w->co       = mco_running();   /* the wait node: this fiber, by pointer */
    w->channel  = st;
    w->is_recv  = true;
    w->send_val = 0;
    w->recv_val = 0;
    w->next     = NULL;
    w->prev     = NULL;
    w->peek     = true;
    nova_aint_init(&w->fired, 0);
    nova_abool_init(&w->cancelled, false);
    _nova_waiter_insert_locked(w);

    nova_sched_register_pending(sc, sl, w, _nova_channel_waiter_stop_cb);
    /* [221.1 #2050]: an already-cancelled waiter must not park — see recv. */
    if (nova_abool_load(&w->cancelled)) {
        nova_park_mutex_unlock(&st->mu);
    } else {
        nova_sched_park_with_unlock(sc, sl, _nova_unlock_mutex_cb, &st->mu);
    }
    nova_sched_unregister_pending(sc, sl);

    nova_park_mutex_lock(&st->mu);
    if (w->channel) _nova_waiter_unlink_locked(w);
    /* Plan 221.1 №165: `w->cancelled` too — a directly wrapped
     * `supervised(cancel:/timeout:)` reaches this waiter by a targeted
     * single-slot wake (see recv). */
    if (nova_abool_load(&sc->cancel_requested) || nova_abool_load(&w->cancelled)) {
        nova_park_mutex_unlock(&st->mu);
        nova_throw_cancel_reason(
            nova_str_from_cstr("scope cancelled"),
            sc->cancel_reason_ptr);
    }
    nova_park_mutex_unlock(&st->mu);
    /* A wake with nothing this call asks for: park again. */
  }
}

static inline NovaChanTryResult nova_chan_reader_try_recv(Nova_ChanReader* rx) {
    Nova_ChannelState* st = rx->state;
    nova_park_mutex_lock(&st->mu);
    if (st->count == 0) {
        NovaChanTryTag tag = nova_abool_load(&st->closed) ?
                              NOVA_CHAN_TRY_CLOSED : NOVA_CHAN_TRY_EMPTY;
        nova_park_mutex_unlock(&st->mu);
        return (NovaChanTryResult){ .tag = tag, .value = 0 };
    }
    nova_int v = st->buf[st->head];
    st->head = (st->head + 1) % st->cap;
    st->count--;
    (void)_nova_channel_wake_send(st);
    nova_park_mutex_unlock(&st->mu);
    return (NovaChanTryResult){ .tag = NOVA_CHAN_TRY_OK, .value = v };
}

/* Snapshot read accessors. count/cap accessed под lock'ом; closed atomic. */
static inline nova_int  nova_chan_reader_len(Nova_ChanReader* rx) {
    nova_park_mutex_lock(&rx->state->mu);
    nova_int n = (nova_int)rx->state->count;
    nova_park_mutex_unlock(&rx->state->mu);
    return n;
}
static inline nova_int  nova_chan_reader_capacity(Nova_ChanReader* rx) {
    return (nova_int)rx->state->cap;  /* immutable after init */
}
static inline nova_bool nova_chan_reader_is_closed(Nova_ChanReader* rx) {
    return (nova_bool)nova_abool_load(&rx->state->closed);
}

/* Plan 44.1 R1 B2: symmetric reader-side close. Wakes all parked senders
 * who then return `false` from `send()`. Subsequent sends return false
 * immediately (reader_closed atomic load fast-path). */
static inline void nova_chan_reader_close(Nova_ChanReader* rx) {
    Nova_ChannelState* st = rx->state;
    nova_park_mutex_lock(&st->mu);
    if (nova_abool_load(&st->reader_closed)) {
        nova_park_mutex_unlock(&st->mu);
        return;
    }
    nova_abool_store(&st->reader_closed, true);
    /* Wake all parked senders — they will see reader_closed and return.
     * Plan 173.1 [M-chan-close-phantom-zero]: no fired=1 CAS — close-side
     * wake transfers no value (see nova_chan_writer_close). The woken
     * sender's retry loop re-checks reader_closed → honest false. */
    while (st->send_waiters) {
        BaseWaiter* w = st->send_waiters;
        _nova_waiter_unlink_locked(w);
        _nova_channel_ready_waiter(w);
    }
    nova_park_mutex_unlock(&st->mu);
}

/* ── Sender ────────────────────────────────────────────────────── */

/* Returns true if value was sent, false if channel is closed (Plan 30 Ф.1).
 *
 * Plan 173.1 [M-chan-spurious-wake-retry] (2026-07-09): retry loop — a parked
 * send-waiter woken SPURIOUSLY (not fired, channel still open) must RE-PARK,
 * not «treat as send=false»: the pre-fix tail silently DROPPED the value on a
 * spurious wake (parallel-for collection lost elements under armed M:N at
 * N≥1000, plan83_* corpora). Mirrors the recv-side fix above; Go's chansend
 * loops the same way. */
static inline nova_bool nova_chan_writer_send(Nova_ChanWriter* tx, nova_int v) {
    Nova_ChannelState* st = tx->state;
  for (;;) {
    /* Fast-path closed check (Plan 44.1 R1 A2: re-check under lock). */
    if (nova_abool_load(&st->closed) || nova_abool_load(&st->reader_closed)) {
        return 0;
    }

    nova_park_mutex_lock(&st->mu);

    /* Re-check closed under lock. */
    if (nova_abool_load(&st->closed) || nova_abool_load(&st->reader_closed)) {
        nova_park_mutex_unlock(&st->mu);
        return 0;
    }

    /* Direct hand-off to a parked receiver (Plan 44.1 B1 direct-copy):
     * skip the buffer entirely если есть recv-waiter. */
    if (st->recv_waiters) {
        if (_nova_channel_wake_recv_with_value(st, v)) {
            nova_park_mutex_unlock(&st->mu);
            return 1;
        }
        /* All recv_waiters were cancelled — fall through to push. */
    }

    /* Buffer has room → push and return. */
    if (st->count < st->cap) {
        int64_t tail = (st->head + st->count) % st->cap;
        st->buf[tail] = v;
        st->count++;
        nova_park_mutex_unlock(&st->mu);
        return 1;
    }

    /* Need to park. Plan 44.1 audit R8-4: stack-allocated waiter — обоснование
     * полностью разобрано в nova_chan_reader_recv выше. Сжатый summary:
     *   Linux/macOS: arena GC root покрывает suspended fiber stacks ⇒ safe.
     *   Windows: calloc'нутые stacks НЕ GC roots ⇒ heap fallback. */
    NovaFiberQueue* sc = _nova_active_scope;
    int             sl = _nova_active_slot;
    if (!sc || sl < 0) {
        nova_park_mutex_unlock(&st->mu);
        nova_throw(nova_str_from_cstr("send called outside fiber context"));
    }

#if (defined(__linux__) || defined(__APPLE__))
    BaseWaiter w_storage;
    BaseWaiter* w = &w_storage;
#else
    BaseWaiter* w = (BaseWaiter*)nova_alloc(sizeof(BaseWaiter));
#endif
    w->scope    = sc;
    w->slot     = sl;
    w->co       = mco_running();   /* the wait node: this fiber, by pointer */
    w->channel  = st;
    w->is_recv  = false;
    w->send_val = v;
    w->recv_val = 0;
    w->next     = NULL;
    w->prev     = NULL;
    w->peek     = false;
    nova_aint_init(&w->fired, 0);
    nova_abool_init(&w->cancelled, false);
    _nova_waiter_insert_locked(w);

    nova_sched_register_pending(sc, sl, w, _nova_channel_waiter_stop_cb);
    /* [221.1 #2050] same as recv above: an already-cancelled waiter must
     * not park (SYNC stop_cb, wake already spent) — release the lock the
     * park would have released; the cancelled check follows the re-lock. */
    if (nova_abool_load(&w->cancelled)) {
        nova_park_mutex_unlock(&st->mu);
    } else {
    nova_sched_park_with_unlock(sc, sl, _nova_unlock_mutex_cb, &st->mu);
    }
    nova_sched_unregister_pending(sc, sl);

    nova_park_mutex_lock(&st->mu);

    /* Plan 49 Ф.2: kind=CANCEL + reason — отмена не должна re-throw'иться
     * как Fail в supervised_run.
     * Plan 221.1 №165: also honor `w->cancelled` — see nova_chan_reader_recv's
     * matching comment above (same rationale, `send()` twin). */
    /* Wait rule В6: `fired` before the cancel check, as in recv. A receiver
     * that won the CAS under this lock already took `send_val` (into its
     * own result or into the buffer); the transfer happened, and the
     * sender reports it — a CANCEL here reported a send that never was. */
    int32_t fired = nova_aint_load(&w->fired);
    if (!fired &&
        (nova_abool_load(&sc->cancel_requested) || nova_abool_load(&w->cancelled))) {
        if (w->channel) _nova_waiter_unlink_locked(w);
        nova_park_mutex_unlock(&st->mu);
        nova_throw_cancel_reason(
            nova_str_from_cstr("scope cancelled"),
            sc->cancel_reason_ptr);
    }

    /* fired=1 means recv-side / close picked us up. If close — return false. */
    nova_bool closed_now = nova_abool_load(&st->closed) ||
                           nova_abool_load(&st->reader_closed);
    if (w->channel) _nova_waiter_unlink_locked(w);
    nova_park_mutex_unlock(&st->mu);

    if (fired) return 1;
    if (closed_now) return 0;
    /* [M-chan-spurious-wake-retry]: not fired + still open = SPURIOUS wake —
     * loop back and retry the whole send (immediate hand-off / buffer push /
     * re-park). The pre-fix «treat as send=false» dropped the value. Note the
     * fired-before-closed order: a waiter promoted into the buffer right
     * before a concurrent close DID transfer — that's a successful send. */
  }
}

static inline NovaChanTryResult nova_chan_writer_try_send(Nova_ChanWriter* tx, nova_int v) {
    Nova_ChannelState* st = tx->state;
    nova_park_mutex_lock(&st->mu);
    if (nova_abool_load(&st->closed) || nova_abool_load(&st->reader_closed)) {
        nova_park_mutex_unlock(&st->mu);
        return (NovaChanTryResult){ .tag = NOVA_CHAN_TRY_CLOSED, .value = 0 };
    }
    /* Direct hand-off to parked receiver. */
    if (st->recv_waiters) {
        if (_nova_channel_wake_recv_with_value(st, v)) {
            nova_park_mutex_unlock(&st->mu);
            return (NovaChanTryResult){ .tag = NOVA_CHAN_TRY_OK, .value = 0 };
        }
    }
    if (st->count >= st->cap) {
        nova_park_mutex_unlock(&st->mu);
        return (NovaChanTryResult){ .tag = NOVA_CHAN_TRY_EMPTY, .value = 0 };
    }
    int64_t tail = (st->head + st->count) % st->cap;
    st->buf[tail] = v;
    st->count++;
    nova_park_mutex_unlock(&st->mu);
    return (NovaChanTryResult){ .tag = NOVA_CHAN_TRY_OK, .value = 0 };
}

/* Plan 44.1 R1 A1: writer_count decrement через Release-fetch_sub; thread
 * that drove count to zero issues Acquire fence before reading owned
 * state — classic refcount idiom (Boost.Atomic, Rust Arc::drop). */
static inline void nova_chan_writer_close(Nova_ChanWriter* tx) {
    if (tx->writer_closed) return;  /* per-writer idempotent guard */
    tx->writer_closed = true;
    Nova_ChannelState* st = tx->state;
    int32_t prev = nova_aint_fetch_sub_release(&st->writer_count);
    if (prev != 1) return;  /* other writers still alive */

    /* We drove count to zero — Acquire fence pairs with all prior Release
     * decrements + earlier writes by other writers. */
    nova_thread_fence_acquire();

    nova_park_mutex_lock(&st->mu);
    nova_abool_store(&st->closed, true);
    /* Wake all parked recv- and send-waiters under lock.
     *
     * Plan 173.1 [M-chan-close-phantom-zero] (2026-07-09): do NOT CAS
     * fired=1 here. `fired` means «a VALUE was transferred to/from this
     * waiter» — the close-side wake transfers nothing. Setting it made a
     * parked recv return Some(recv_val=0) — a PHANTOM ZERO appended to
     * every parallel-for collection whose drain was parked at close time
     * (len = N+1, surfaced by the 173.1 channel lowering at N≥1000) — and
     * made a parked send (with the fired-first return order) report a
     * commit that never happened. Leave fired=0: the woken side re-checks
     * state under lock — recv sees closed+empty → honest None; send's
     * retry loop sees closed → honest false. Waiters still in the list
     * always have fired=0 (fired waiters are unlinked by their wake
     * helpers under this same lock), so no claim is being raced here. */
    while (st->recv_waiters) {
        BaseWaiter* w = st->recv_waiters;
        _nova_waiter_unlink_locked(w);
        _nova_channel_ready_waiter(w);
    }
    while (st->send_waiters) {
        BaseWaiter* w = st->send_waiters;
        _nova_waiter_unlink_locked(w);
        _nova_channel_ready_waiter(w);
    }
    nova_park_mutex_unlock(&st->mu);
}

/* Plan 30 Ф.2: clone creates a second writer sharing the same channel
 * state. Plan 44.1 R1 A1: atomic increment. */
static inline Nova_ChanWriter* nova_chan_writer_clone(Nova_ChanWriter* tx) {
    nova_aint_inc(&tx->state->writer_count);
    Nova_ChanWriter* clone = (Nova_ChanWriter*)nova_alloc(sizeof(Nova_ChanWriter));
    clone->state         = tx->state;
    clone->writer_closed = false;
    return clone;
}

static inline nova_int  nova_chan_writer_len(Nova_ChanWriter* tx) {
    nova_park_mutex_lock(&tx->state->mu);
    nova_int n = (nova_int)tx->state->count;
    nova_park_mutex_unlock(&tx->state->mu);
    return n;
}
/* The send twin of nova_chan_reader_wait_ready: a lone send arm with a
 * guard waits until the channel could take its value (a parked sender
 * exists only over a full buffer, so room is what a take gives back),
 * then the guard is asked, and only a `true` sends. Returns, with nothing
 * sent: 1 — there is room; 2 — the channel is closed for sends. A peek
 * waiter in the send list is marked `fired` by _nova_channel_wake_send
 * and left there: its value is not promoted. */
static inline int nova_chan_writer_wait_ready(Nova_ChanWriter* tx, int closed_only) {
    Nova_ChannelState* st = tx->state;
  for (;;) {
    nova_park_mutex_lock(&st->mu);
    if (!closed_only && st->count < st->cap) {
        nova_park_mutex_unlock(&st->mu);
        return 1;
    }
    if (nova_abool_load(&st->closed) || nova_abool_load(&st->reader_closed)) {
        nova_park_mutex_unlock(&st->mu);
        return 2;
    }

    NovaFiberQueue* sc = _nova_active_scope;
    int             sl = _nova_active_slot;
    if (!sc || sl < 0) {
        nova_park_mutex_unlock(&st->mu);
        nova_throw(nova_str_from_cstr("select called outside fiber context"));
    }

#if (defined(__linux__) || defined(__APPLE__))
    BaseWaiter w_storage;
    BaseWaiter* w = &w_storage;
#else
    BaseWaiter* w = (BaseWaiter*)nova_alloc(sizeof(BaseWaiter));
#endif
    w->scope    = sc;
    w->slot     = sl;
    w->co       = mco_running();   /* the wait node: this fiber, by pointer */
    w->channel  = st;
    w->is_recv  = false;
    w->send_val = 0;
    w->recv_val = 0;
    w->next     = NULL;
    w->prev     = NULL;
    w->peek     = true;
    nova_aint_init(&w->fired, 0);
    nova_abool_init(&w->cancelled, false);
    _nova_waiter_insert_locked(w);

    nova_sched_register_pending(sc, sl, w, _nova_channel_waiter_stop_cb);
    /* [221.1 #2050]: an already-cancelled waiter must not park — see send. */
    if (nova_abool_load(&w->cancelled)) {
        nova_park_mutex_unlock(&st->mu);
    } else {
        nova_sched_park_with_unlock(sc, sl, _nova_unlock_mutex_cb, &st->mu);
    }
    nova_sched_unregister_pending(sc, sl);

    nova_park_mutex_lock(&st->mu);
    if (w->channel) _nova_waiter_unlink_locked(w);
    if (nova_abool_load(&sc->cancel_requested) || nova_abool_load(&w->cancelled)) {
        nova_park_mutex_unlock(&st->mu);
        nova_throw_cancel_reason(
            nova_str_from_cstr("scope cancelled"),
            sc->cancel_reason_ptr);
    }
    nova_park_mutex_unlock(&st->mu);
    /* A wake with nothing this call asks for: park again. */
  }
}

static inline nova_int  nova_chan_writer_capacity(Nova_ChanWriter* tx) {
    return (nova_int)tx->state->cap;
}
static inline nova_bool nova_chan_writer_is_closed(Nova_ChanWriter* tx) {
    return (nova_bool)(nova_abool_load(&tx->state->closed) ||
                       nova_abool_load(&tx->state->reader_closed));
}

/* ── Select — D94 (Plan 31) ────────────────────────────────────── */

/* Plan 44.1 Ф.3-extended (2026-05-12): per-call adaptive storage без cap'а.
 *
 * Caller (codegen emit_select) выделяет SelectSlot _arms[n_ch] +
 * SelectWaiter _waiters[n_ch] на стеке (compound literal, размер
 * literal на codegen-time, MSVC-compatible — не VLA), передаёт указатели
 * в nova_select_init. Storage = ровно n_ch слотов, zero-fill только
 * используемые. Stack frame ~80n байт на одну select-операцию.
 *
 * Plan 44.1 Ф.1 (с Plan 23 M:N) добавит atomics/selectdone CAS/
 * doubly-linked в SelectWaiter, не меняя storage layout. */

typedef struct {
    Nova_ChannelState* chan;     /* NULL = slot unused or default arm */
    bool               is_recv;
    nova_int           send_val;
    bool               guard;   /* false → arm disabled */
    bool               wildcard; /* true = `_ = rx` fires on closed too; false = `Some(v) = rx` needs data */
    bool               want_none; /* Plan 173 Ф.3 п.3: `None = rx` — fires ТОЛЬКО на closed+empty (recv→None), НЕ на value */
} SelectSlot;

/* SelectWaiter struct defined earlier via BaseWaiter composition (Plan 44.1 C1). */

/* arms и waiters — caller-provided storage (compound literal в emit'е
 * со размером n_arms, literal на codegen-time). */
typedef struct {
    SelectSlot*     arms;      /* caller-provided, size = n_arms */
    SelectWaiter*   waiters;   /* caller-provided, size = n_arms */
    int             n_arms;    /* number of channel arms (excl. default) */
    int             which;     /* arm that fired: 0..n_arms-1, or -2 = default */
    nova_int        recv_val;  /* received value for winning recv arm */
    NovaFiberQueue* scope;     /* filled by generated code before park */
    int             slot;      /* filled by generated code before park */
} SelectCtx;

static inline SelectCtx nova_select_init(int n_arms,
                                           SelectSlot* arms_storage,
                                           SelectWaiter* waiters_storage) {
    SelectCtx ctx;
    int i;
    ctx.arms     = arms_storage;
    ctx.waiters  = waiters_storage;
    ctx.n_arms   = n_arms;
    ctx.which    = -1;
    ctx.recv_val = 0;
    ctx.scope    = NULL;
    ctx.slot     = -1;
    /* Zero-fill ровно n_arms слотов. */
    for (i = 0; i < n_arms; i++) {
        ctx.arms[i].chan      = NULL;
        ctx.arms[i].is_recv   = false;
        ctx.arms[i].send_val  = 0;
        ctx.arms[i].guard     = false;
        ctx.arms[i].wildcard  = false;
        ctx.arms[i].want_none = false;
        /* BaseWaiter prefix — обнуляем поля чтобы valid state. */
        ctx.waiters[i].base.scope    = NULL;
        ctx.waiters[i].base.slot     = -1;
        ctx.waiters[i].base.co       = NULL;
        ctx.waiters[i].base.channel  = NULL;
        ctx.waiters[i].base.is_recv  = false;
        ctx.waiters[i].base.send_val = 0;
        ctx.waiters[i].base.recv_val = 0;
        ctx.waiters[i].base.next     = NULL;
        ctx.waiters[i].base.prev     = NULL;
        nova_aint_init(&ctx.waiters[i].base.fired, 0);
        nova_abool_init(&ctx.waiters[i].base.cancelled, false);
        ctx.waiters[i].base.peek     = false;
        ctx.waiters[i].arm_idx       = i;
    }
    return ctx;
}

static inline void nova_select_set_recv(SelectCtx* ctx, int n,
                                         Nova_ChanReader* rx, int guard,
                                         int wildcard, int want_none) {
    if (n < 0 || n >= ctx->n_arms) return;
    ctx->arms[n].chan      = rx ? rx->state : NULL;
    ctx->arms[n].is_recv   = true;
    ctx->arms[n].guard     = (bool)guard;
    ctx->arms[n].wildcard  = (bool)wildcard;
    ctx->arms[n].want_none = (bool)want_none;
}

static inline void nova_select_set_send(SelectCtx* ctx, int n,
                                         Nova_ChanWriter* tx, nova_int val,
                                         int guard) {
    if (n < 0 || n >= ctx->n_arms) return;
    ctx->arms[n].chan      = tx ? tx->state : NULL;
    ctx->arms[n].is_recv   = false;
    ctx->arms[n].send_val  = val;
    ctx->arms[n].guard     = (bool)guard;
    ctx->arms[n].wildcard  = false;
    ctx->arms[n].want_none = false;
}

/* Xorshift32 — fairness shuffle RNG seeded by ctx address. */
static inline uint32_t _nova_sel_rng(uint32_t* s) {
    *s ^= *s << 13; *s ^= *s >> 17; *s ^= *s << 5;
    return *s;
}

/* Plan 44.1 audit round 7 (2026-05-12): fire on_select_lost for arms
 * that did NOT win the select. Must be called on BOTH paths:
 *   - try_immediate win (NEW — раньше callback пропускался, и Time.after
 *     timer оставался active forever → накопление uv handles → SEGV
 *     на ~35 итерациях при использовании Time.after в hot loop).
 *   - park path (already calls this в нижнем участке after park).
 *
 * Caller передаёт ctx->which == winning arm index (0..n_arms-1) или -1
 * если победил не один arm (e.g., все closed). */
static inline void _nova_select_fire_lost(SelectCtx* ctx) {
    int n = ctx->n_arms, i;
    for (i = 0; i < n; i++) {
        if (i == ctx->which) continue;
        SelectSlot* arm = &ctx->arms[i];
        if (!arm->chan || !arm->guard) continue;
        if (arm->chan->on_select_lost) {
            arm->chan->on_select_lost(arm->chan);
        }
    }
}

/* Try all enabled arms once in random order. Returns 1 if an arm fired.
 * Sets ctx->which and ctx->recv_val on success.
 *
 * Plan 44.1 R2: each channel locked individually around its mutation.
 * Plan 44.1 R2 §6: no need to hold multiple locks (optimistic re-scan
 * via post-park retry replaces "hold-all" Go pattern).
 *
 * Plan 44.1 audit round 7: fire on_select_lost для losing arms перед return.
 * Без этого Time.after timer arm оставался active даже когда recv arm выигрывал. */
static inline int nova_select_try_immediate(SelectCtx* ctx) {
    int n = ctx->n_arms, i, j;
    /* Fisher-Yates shuffle (Plan 44.1 Ф.3 final): alloca = ровно n. */
    int* order = (int*)alloca((size_t)n * sizeof(int));
    for (i = 0; i < n; i++) order[i] = i;

    /* Plan 44.1 audit R8-5 (2026-05-13): seed Fisher-Yates RNG с непредсказуемой
     * компонентой. Раньше `(uintptr_t)ctx ^ 0xdeadbeef` — same ctx
     * (compound literal на той же стек-позиции) на consecutive `select`
     * iterations в loop = same seed = same shuffle order → starvation.
     * Используем `__builtin_readcyclecounter()` если доступен (clang/gcc 14+),
     * иначе монотонный counter через static. */
    static nova_atomic_int _nova_sel_rng_tick = 0;
    uint32_t tick = (uint32_t)nova_aint_inc(&_nova_sel_rng_tick);
    uint32_t rng = ((uint32_t)(uintptr_t)ctx) ^ 0xdeadbeef ^ tick;
    if (!rng) rng = 1;
    for (i = n - 1; i > 0; i--) {
        j = (int)(_nova_sel_rng(&rng) % (uint32_t)(i + 1));
        int tmp = order[i]; order[i] = order[j]; order[j] = tmp;
    }

    for (i = 0; i < n; i++) {
        int idx = order[i];
        SelectSlot* arm = &ctx->arms[idx];
        if (!arm->chan || !arm->guard) continue;
        Nova_ChannelState* st = arm->chan;

        nova_park_mutex_lock(&st->mu);
        if (arm->is_recv) {
            /* Plan 173 Ф.3 п.3: value-ready fires для `Some(v)=rx`/`_=rx`, но
             * НЕ для `None=rx` (None-арм ждёт closed+empty, не значение). */
            if (st->count > 0 && !arm->want_none) {
                nova_int v = st->buf[st->head];
                st->head = (st->head + 1) % st->cap;
                st->count--;
                (void)_nova_channel_wake_send(st);
                nova_park_mutex_unlock(&st->mu);
                ctx->which = idx; ctx->recv_val = v;
                _nova_select_fire_lost(ctx);
                return 1;
            }
            /* closed+empty (recv→None): wildcard `_ = rx` И `None = rx` fires;
             * bound `Some(v) = rx` НЕ fires (нет значения). Plan 173 Ф.3 п.3. */
            if (nova_abool_load(&st->closed) && st->count == 0
                && (arm->wildcard || arm->want_none)) {
                nova_park_mutex_unlock(&st->mu);
                ctx->which = idx; ctx->recv_val = 0;
                _nova_select_fire_lost(ctx);
                return 1;
            }
        } else {
            if (!nova_abool_load(&st->closed) &&
                !nova_abool_load(&st->reader_closed) &&
                st->count < st->cap) {
                /* Hand-off to parked receiver if any (direct-copy). */
                if (st->recv_waiters &&
                    _nova_channel_wake_recv_with_value(st, arm->send_val)) {
                    nova_park_mutex_unlock(&st->mu);
                    ctx->which = idx;
                    _nova_select_fire_lost(ctx);
                    return 1;
                }
                /* Push into buffer. */
                int64_t tail = (st->head + st->count) % st->cap;
                st->buf[tail] = arm->send_val;
                st->count++;
                nova_park_mutex_unlock(&st->mu);
                ctx->which = idx;
                _nova_select_fire_lost(ctx);
                return 1;
            }
        }
        nova_park_mutex_unlock(&st->mu);
    }
    return 0;
}

/* stop_cb for select-arm cancel-during-park. Plan 44.1 R2 C2: lock-free —
 * just set the atomic cancelled flag; wake helpers skip lazily. Wait rule
 * В5: the flag is all (see _nova_channel_waiter_stop_cb); the cancel walk
 * that called this readies the fiber. */
static NovaStopMode _nova_select_waiter_stop_cb(void* handle) {
    SelectWaiter* w = (SelectWaiter*)handle;
    nova_abool_store(&w->base.cancelled, true);
    return NOVA_STOP_SYNC;
}

/* Unlink select waiter under channel lock. Caller MUST hold w->base.channel->mu. */
static inline void _nova_sel_waiter_unlink_locked(SelectWaiter* w) {
    _nova_waiter_unlink_locked(&w->base);
}

/* D94 rule 7: count the arms that could still unblock this select — an
 * enabled arm whose channel is not closed, or a closed one that still owes
 * a value (a recv arm over a non-empty buffer). Each channel is read under
 * its own lock. 0 means the select has no outcome left: the pre-check
 * throws on it, and so does the exit of a park that started when the
 * count was positive. */
static inline int _nova_select_count_live(SelectCtx* ctx) {
    int live = 0;
    for (int i = 0; i < ctx->n_arms; i++) {
        SelectSlot* arm = &ctx->arms[i];
        if (!arm->chan || !arm->guard) continue;
        nova_park_mutex_lock(&arm->chan->mu);
        nova_bool cl  = nova_abool_load(&arm->chan->closed);
        nova_bool rcl = nova_abool_load(&arm->chan->reader_closed);
        /* Plan 173 Ф.3 п.3: a closed+empty recv arm owes nothing; a `None`
         * arm over a closed channel waits for nothing either (its buffered
         * values are a sibling `Some` arm's to drain — no extra waiter). */
        if (arm->is_recv && cl && (arm->chan->count == 0 || arm->want_none)) {
            nova_park_mutex_unlock(&arm->chan->mu);
            continue;
        }
        if (!arm->is_recv && (cl || rcl)) {
            nova_park_mutex_unlock(&arm->chan->mu);
            continue;
        }
        nova_park_mutex_unlock(&arm->chan->mu);
        live++;
    }
    return live;
}

static inline nova_bool _nova_select_ready(void* arg) {
    SelectCtx* ctx = (SelectCtx*)arg;
    if (nova_abool_load(&ctx->scope->cancel_requested)) return true;
    for (int i = 0; i < ctx->n_arms; i++) {
        SelectSlot* arm = &ctx->arms[i];
        BaseWaiter* w = &ctx->waiters[i].base;
        if (!arm->chan || !arm->guard) continue;
        if (w->scope && nova_abool_load(&w->cancelled)) return true;

        Nova_ChannelState* st = arm->chan;
        nova_park_mutex_lock(&st->mu);
        /* The transfer and unlink must finish before we read its result.
         * Also detect a channel that became ready before registration. */
        nova_bool closed = nova_abool_load(&st->closed);
        nova_bool ready = w->scope && !w->channel;
        if (arm->is_recv) {
            ready = ready || (st->count > 0 && !arm->want_none) ||
                    (closed && st->count == 0 && (arm->wildcard || arm->want_none));
        } else {
            ready = ready || (!closed && !nova_abool_load(&st->reader_closed) &&
                              st->count < st->cap);
        }
        nova_park_mutex_unlock(&st->mu);
        if (ready) return true;
    }
    /* A channel closed while we were parked unlinks its waiter and wakes
     * us with no value transferred (nova_chan_writer_close). Nothing is
     * ready then — and if no arm can unblock any more, re-parking would
     * wait for a waker that no longer exists (registry 221.1, the close
     * of a parked `Some` arm). Leaving the park is the only move;
     * nova_select_park re-counts under the lock and throws. */
    return _nova_select_count_live(ctx) == 0;
}

/* Park until one select arm becomes ready. ctx->scope and ctx->slot must
 * be set before calling. On return ctx->which / ctx->recv_val are filled.
 *
 * Plan 44.1 R1/R2: production-grade protocol.
 *   - Plan 44.1 R2 §6: each channel locked individually around its
 *     waiter registration (no hold-all-locks). Post-park retry via
 *     try_immediate replaces Go's hold-all pattern — equivalent
 *     correctness, less lock traffic.
 *   - Plan 44.1 R3-1: BaseWaiter chain lives on fiber stack via compound
 *     literal; Boehm scans parked fiber stacks → safe.
 *   - Plan 44.1 R2 C3: panic if no enabled arms (silent forever-park is bug).
 *   - Plan 44.1 R3-7: post-park MUST re-check fired/try_immediate (spurious
 *     wakes allowed; correctness mechanism not optimization).
 */
static inline void nova_select_park(SelectCtx* ctx) {
    int n = ctx->n_arms, i;

    /* Plan 44.1 R2 C3: panic on no-enabled-arm. */
    int n_enabled = 0;
    for (i = 0; i < n; i++) {
        if (ctx->arms[i].chan && ctx->arms[i].guard) n_enabled++;
    }
    if (n_enabled == 0) {
        nova_throw(nova_str_from_cstr("select: no enabled arm"));
    }

    /* Plan 44.1 audit R8-3 (2026-05-13): retry try_immediate ПЕРЕД
     * can_unblock check. Между pre-check и park-registration channel
     * может стать ready (concurrent send). Без retry мы можем panic'нуть
     * "all channels closed" хотя данные пришли. Под bootstrap single-thread
     * не проявится; под M:N — wake lost.
     *
     * Note: try_immediate уже вызывается через codegen ПЕРЕД nova_select_park,
     * но между ними может быть scheduler yield. Retry дешёвый (мутекс +
     * шафлинг), correctness важнее. */
    if (nova_select_try_immediate(ctx)) {
        return;
    }

    /* D94 Ф.6 (pre-check): count arms that could ever unblock us
     * (the count and its Plan 173 Ф.3 п.3 exclusions live in
     * _nova_select_count_live). */
    if (_nova_select_count_live(ctx) == 0) {
        nova_throw(nova_str_from_cstr("select: all channels closed"));
    }

    NovaFiberQueue* scope = ctx->scope;
    int             slot  = ctx->slot;
    if (!scope || slot < 0) {
        fprintf(stderr, "nova: nova_select_park: scope/slot not set\n");
        abort();
    }

    /* One round = register on every arm, park, decide. A round that ends
     * with no winner and at least one live arm (the readiness that woke
     * us was taken by another fiber before we resumed) starts the next
     * round; one with no live arm left throws below. */
    for (;;) {
        /* Register a SelectWaiter on every enabled arm's channel waiter-list.
         * Each channel is locked individually for registration.
         *
         * Race window between two registrations is fine: a producer that
         * fires waiter i fires its CAS; post-park retry of try_immediate
         * sees the consumed state and picks the winner. */
        int registered = 0;
        for (i = 0; i < n; i++) {
            SelectSlot*   arm = &ctx->arms[i];
            SelectWaiter*   w = &ctx->waiters[i];
            w->base.channel = NULL;
            w->base.scope = NULL;
            if (!arm->chan || !arm->guard) continue;
            Nova_ChannelState* st = arm->chan;
            nova_park_mutex_lock(&st->mu);
            nova_bool cl  = nova_abool_load(&st->closed);
            nova_bool rcl = nova_abool_load(&st->reader_closed);
            /* Plan 173 Ф.3 п.3: не регистрируем waiter на closed-канал для recv
             * (closed+empty) и для `None=rx` на любом closed (см.
             * _nova_select_count_live). */
            if ((arm->is_recv && cl && (st->count == 0 || arm->want_none)) ||
                (!arm->is_recv && (cl || rcl))) {
                nova_park_mutex_unlock(&st->mu);
                continue;
            }
            w->base.scope    = scope;
            w->base.slot     = slot;
            w->base.co       = mco_running();   /* the wait node: this fiber */
            w->base.channel  = st;
            w->base.is_recv  = arm->is_recv;
            w->base.send_val = arm->send_val;
            w->base.recv_val = 0;
            w->base.next     = NULL;
            w->base.prev     = NULL;
            nova_aint_init(&w->base.fired, 0);
            nova_abool_init(&w->base.cancelled, false);
            w->base.peek     = false;
            w->arm_idx       = i;
            _nova_waiter_insert_locked(&w->base);
            nova_park_mutex_unlock(&st->mu);
            nova_sched_register_pending(scope, slot, w, _nova_select_waiter_stop_cb);
            registered++;
        }

        if (registered) nova_sched_park_until(scope, slot, _nova_select_ready, ctx);
        nova_sched_unregister_pending(scope, slot);

        /* Unlink remaining waiters under their channel's lock. */
        for (i = 0; i < n; i++) {
            SelectWaiter* w = &ctx->waiters[i];
            if (!w->base.scope) continue;
            Nova_ChannelState* st = ctx->arms[i].chan;
            nova_park_mutex_lock(&st->mu);
            if (w->base.channel) {
                _nova_waiter_unlink_locked(&w->base);
            }
            nova_park_mutex_unlock(&st->mu);
        }

        /* Plan 49 Ф.2: kind=CANCEL (select-сайт).
         * Plan 221.1 №165: also honor any arm's `w->base.cancelled` — same
         * rationale as nova_chan_reader_recv/send above (a directly, non-
         * `spawn`'d nested `supervised(cancel:/timeout:)` reaches select's
         * waiters via a targeted single-slot wake, which stamps `cancelled` on
         * each registered SelectWaiter's base but is invisible to a check of
         * `scope->cancel_requested` alone — `scope` here is the OWNER's real
         * ambient scope, D439). */
        /* Identify the winning arm. First check fired flags (a producer's wake
         * helper already CAS'd one of our waiters and copied value into its
         * recv_val via direct-copy, Plan 44.1 R8-6). Read BEFORE the cancel
         * check (wait rule В6, readiness beats cancellation): a wake helper
         * that won the CAS took the value out of its channel for us; a
         * cancel landing between that and our resume used to throw CANCEL
         * and the value reached nobody. Only a FIRED arm outranks the
         * cancel — a state that is merely ready still yields to it. */
        ctx->which = -1;
        for (i = 0; i < n; i++) {
            SelectWaiter* w = &ctx->waiters[i];
            if (nova_aint_load(&w->base.fired)) {
                ctx->which = w->arm_idx;
                ctx->recv_val = w->base.recv_val;  /* direct-copy carrier */
                break;
            }
        }

        if (ctx->which < 0) {
            nova_bool _nv_sel_cancelled = nova_abool_load(&scope->cancel_requested);
            if (!_nv_sel_cancelled) {
                for (i = 0; i < n; i++) {
                    if (nova_abool_load(&ctx->waiters[i].base.cancelled)) {
                        _nv_sel_cancelled = true;
                        break;
                    }
                }
            }
            if (_nv_sel_cancelled) {
                nova_throw_cancel_reason(
                    nova_str_from_cstr("scope cancelled"),
                    scope->cancel_reason_ptr);
            }
        }
        /* No waiter fired — try_immediate retry handles closed-channels case
         * (wildcard) and any state that changed between registration unlinks. */
        if (ctx->which < 0) {
            nova_select_try_immediate(ctx);
        }
        /* Still no winner. No arm can unblock any more — every value arm
         * is closed and empty (the close landed while we were parked):
         * the same outcome the pre-check gives two closed channels, not an
         * endless park. Otherwise the readiness that woke us is gone
         * (another fiber took the value): register afresh and park again. */
        if (ctx->which < 0) {
            if (_nova_select_count_live(ctx) == 0) {
                nova_throw(nova_str_from_cstr("select: all channels closed"));
            }
            continue;
        }

        /* Plan 44.1 Ф.2 B7 + audit round 7: fire on_select_lost callbacks for
         * arms that did not win. Через shared helper (см. try_immediate path).
         * Если try_immediate уже отстрелял callback'и для нашей ветки —
         * повторный вызов безопасен (NovaAfterState `cancelled` flag идемпотентен). */
        _nova_select_fire_lost(ctx);
        return;
    }
}

/* ── Plan 65 Ф.11: Timer observability counters ────────────────────
 *
 * Counters are unconditionally maintained (cost = 1 atomic incr per
 * alloc/fire/cancel). Atomic primitives use C11 stdatomic when available,
 * else fall back to non-atomic int64 (single-thread bootstrap correct;
 * M:N upgrade tracked in Plan 23).
 *
 * Counters:
 *   alloc_total      — lifetime sum of timer allocations (close_after calls
 *                       that actually got past the fast-path).
 *   alloc_active     — currently-live timers (alloc - fire - cancel).
 *   fired            — naturally fired (timer_cb executed).
 *   cancelled        — cancelled before firing (select_lost or cancel-token).
 *   longest_pending_ms — max libuv ms argument ever passed (rolling
 *                       maximum, not running sample).
 *
 * Bench-history snapshot is dumped via Time.timer_stats() — see fibers.h.
 *
 * [221.1 №TBD] every access to these counters is __atomic RELAXED: timers
 * are armed/fired/cancelled on several loop threads concurrently, and the
 * old plain ++/-- lost increments under M:N (torn metrics, no torn
 * correctness — nothing arbitrates on these values, so no happens-before
 * is needed). */
typedef struct {
    int64_t alloc_total;
    int64_t alloc_active;
    int64_t fired;
    int64_t cancelled;
    int64_t longest_pending_ms;
} NovaTimerStats;

static NovaTimerStats _nova_timer_stats = {0};

/* ── Time.after — D94 timeout channel (Plan 31 Ф.5) ───────────── */

/* Plan 44.1 audit round 8 (2026-05-13): malloc/free вместо nova_alloc.
 *
 * Why: на Windows fiber stacks через calloc (см. D97) и НЕ зарегистрированы
 * как Boehm GC roots. Поэтому SelectWaiter / BaseWaiter в fiber stack
 * могут стать unreachable во время collect cycle → UAF на post-park
 * unlink. Plan 44.1 R6 pin list через static head решал часть проблемы
 * (защищал NovaAfterState от collection), но не решал transitive issue
 * (tx, channel state, recv waiters могут быть на conservative-scan-miss
 * pages).
 *
 * Решение: NovaAfterState не должна быть GC-managed вообще. Это handle
 * для libuv, lifetime = от `Nova_Time_after` до `_nova_after_close_cb`.
 * libuv сам гарантирует callback ordering. Used pattern same как Tokio
 * (raw handle, owned by libuv) и Go runtime (timer struct lives in P-local
 * heap, not Go heap).
 *
 * Преимущества:
 *   1. Linux + Windows symmetric: НЕТ зависимости от Boehm root coverage.
 *   2. Нет pin list → нет global mutex / race под M:N (Plan 23 ready).
 *   3. Heap pressure на nova_alloc уменьшается — Time.after в hot loop
 *      больше не аллоцирует через GC heap.
 *   4. Снимает Windows boundary ~35 итераций (предположительный root cause). */
typedef struct NovaAfterState {
    uv_timer_t              timer;
    Nova_ChanWriter*        tx;
    nova_atomic_int         claimed;    /* [221.1 №TBD-c] CAS 0->1: the single
                                         * fire-or-cancel teardown owner. Was a
                                         * plain bool `cancelled` — three paths
                                         * (fire on the loop, cancel-token from
                                         * any thread, select-lost cleanup)
                                         * check-and-set it non-atomically, and
                                         * two simultaneous winners issued a
                                         * double uv_close (the 376 class). */
    /* Plan 65 Ф.10: cancel-token integration. When timer is allocated inside
     * `supervised(cancel: tok)` scope, we register ourselves as a cancel
     * resource on `tok`. `cancel_token_ref` is the token; `cancel_slot` is
     * the registration index returned by `nova_cancel_token_register_resource`.
     *
     * On natural fire OR on_select_lost, we unregister via cancel_slot so
     * the token doesn't keep a stale handle. On cancel-driven cleanup,
     * the token clears its own slot before invoking us.
     *
     * NULL token / slot==-1 = no cancel-integration (top-level scope or
     * supervised{} without cancel:). */
    void*                   cancel_token_ref;  /* NovaCancelToken* */
    int                     cancel_slot;
    /* Plan 65 Ф.11: metrics — true after first counter increment, prevents
     * double-decrement on cancel+close race. */
    bool                    metrics_alive;
} NovaAfterState;

/* Plan 65 Ф.10/Ф.11: helpers to maintain metrics + cancel-slot
 * de-registration safely. Idempotent — alive-flag prevents double-decrement.
 * Since [221.1 №TBD-c] only the winner of the `claimed` CAS ever calls
 * this, the alive-flag is single-writer; it stays as a cheap guard for the
 * arm-failure paths.
 *
 * Counters are ALWAYS maintained (cost = 1 incr/decr per alloc/fire/cancel)
 * so that TimerMetrics.timer_*() queries (Plan 175 Ф.1; ex-Time.timer_*())
 * return valid values. */
static inline void _nova_after_metrics_dec(NovaAfterState* st, bool counted_as_cancel) {
    if (!st || !st->metrics_alive) return;
    st->metrics_alive = false;
    __atomic_fetch_sub(&_nova_timer_stats.alloc_active, 1, __ATOMIC_RELAXED);
    if (counted_as_cancel) {
        __atomic_fetch_add(&_nova_timer_stats.cancelled, 1, __ATOMIC_RELAXED);
    } else {
        __atomic_fetch_add(&_nova_timer_stats.fired, 1, __ATOMIC_RELAXED);
    }
}

/* Unregister this timer from its bound CancelToken, if any. Idempotent.
 * Forward declaration of helper from fibers.h (declared as void* to avoid
 * type-circularity — actual call goes via function-pointer fetched here). */
static inline void _nova_after_unregister_from_token(NovaAfterState* st) {
    if (!st || !st->cancel_token_ref || st->cancel_slot < 0) return;
    /* Direct call: nova_cancel_token_unregister_resource is inline in
     * fibers.h, but at this point in channels.h fibers.h has already been
     * #included (per nova_rt.h order). So we can call directly. */
    nova_cancel_token_unregister_resource(
        (NovaCancelToken*)st->cancel_token_ref, st->cancel_slot);
    st->cancel_slot = -1;
    st->cancel_token_ref = NULL;
}

static void _nova_after_close_cb(uv_handle_t* h) {
    NovaAfterState* st = (NovaAfterState*)h->data;
    /* libuv guarantees no more callbacks for this handle. Free the
     * uncollectable block (221.1 #1487: see Nova_Time_after). */
    nova_free_uncollectable(st);
}

static void _nova_after_timer_cb(uv_timer_t* h) {
    NovaAfterState* st = (NovaAfterState*)h->data;
    /* [221.1 №TBD-c] single-teardown claim: only the CAS winner closes.
     * A loser (cancel-token or select-lost already claimed) closes nothing
     * — its deferred uv_close owns the handle. */
    int32_t expect = 0;
    if (!nova_aint_cas(&st->claimed, &expect, 1)) return;
    /* Plan 65 Ф.10/Ф.11: counts as fired + clean cancel-slot. */
    _nova_after_metrics_dec(st, /*counted_as_cancel=*/false);
    _nova_after_unregister_from_token(st);
    /* Non-blocking send: channel cap=1, always has room at this point. */
    nova_chan_writer_try_send(st->tx, 1);
    /* Close writer so reader sees channel as closed after consuming the value. */
    nova_chan_writer_close(st->tx);
    uv_close((uv_handle_t*)h, _nova_after_close_cb);
}

/* Plan 44.1 Ф.2 B7: on_select_lost callback — invoked from nova_select_park
 * when Time.after-arm did NOT win. Stops timer + closes uv handle so
 * background event-loop no longer dispatches us. Idempotent via the
 * `claimed` CAS. */
static void _nova_after_on_select_lost(Nova_ChannelState* st) {
    NovaAfterState* after = (NovaAfterState*)st->cleanup_data;
    if (!after) return;
    /* [221.1 №TBD-c] single-teardown claim (CAS): the fire path or the
     * cancel-token path may already own the close — then this is a no-op. */
    int32_t expect = 0;
    if (!nova_aint_cas(&after->claimed, &expect, 1)) return;
    /* Plan 65 Ф.10/Ф.11: counts as cancelled + clean cancel-slot. */
    _nova_after_metrics_dec(after, /*counted_as_cancel=*/true);
    _nova_after_unregister_from_token(after);
    /* Close writer so reader gets closed-state if it's reused outside select.
     * Idempotent through writer_closed guard. */
    nova_chan_writer_close(after->tx);
    /* Plan 83.10.2 (2026-05-26): cross-thread safe.
     * after->timer was created on the loop current when Time.after() was called
     * (worker W's loop). on_select_lost fires from any fiber's thread — possibly
     * a different worker W' after migration. Use defer_close so uv_close runs on
     * W's loop thread. uv_close implies uv_timer_stop — no explicit stop needed.
     * The _nova_after_timer_cb loses the claim CAS on a racing fire, so a
     * fire after this point closes nothing. */
    nova_loop_defer_close(after->timer.loop, (uv_handle_t*)&after->timer,
                          _nova_after_close_cb);
}

/* Plan 65 Ф.10: cancel-token resource callback. Invoked when the
 * CancelToken this timer is registered against fires `cancel()`.
 *
 * The token has already cleared its own slot when this is called — so
 * we don't need to unregister. We do need to claim the teardown, tick
 * metrics, and close the libuv handle.
 *
 * Race contract ([221.1 №TBD-c], was: "Under M:N this MUST become
 * atomic" — M:N is the default runtime now, the MUST came due): this
 * callback may execute concurrently with the normal timer fire /
 * on_select_lost cleanup on other threads. The atomic `claimed` CAS is
 * the single source of truth — only the winner closes; the losers return
 * without touching the handle (a double uv_close is the 376 SIGSEGV
 * class).
 *
 * Plan 83.10.2 (2026-05-26): cancel() fires from any thread (e.g. main
 * calling tok.cancel() while the timer lives on a worker's loop).
 * uv_close must run on the timer's loop thread — use defer_close. */
static void _nova_after_cancel_resource_cb(void* handle) {
    NovaAfterState* after = (NovaAfterState*)handle;
    if (!after) return;
    int32_t expect = 0;
    if (!nova_aint_cas(&after->claimed, &expect, 1)) return;
    /* Slot already cleared by cancel_reason loop; nothing to unregister. */
    after->cancel_token_ref = NULL;
    after->cancel_slot = -1;
    _nova_after_metrics_dec(after, /*counted_as_cancel=*/true);
    nova_chan_writer_close(after->tx);
    /* Plan 83.10.2: defer uv_close to the timer's loop thread.
     * uv_close implies uv_timer_stop — explicit stop not needed.
     * The timer_cb loses the claim CAS on a racing fire and closes
     * nothing. */
    nova_loop_defer_close(after->timer.loop, (uv_handle_t*)&after->timer,
                          _nova_after_close_cb);
}

/* Create a channel that receives one value after `ms` milliseconds.
 * Returns the reader end.  The timer fires in the event-loop background;
 * no fiber is parked.  Use in a select arm:
 *   Some(_) = Time.after(100) => { ... }  // timeout branch
 *
 * Plan 44.1 Ф.2 B7: if reader is used in select and another arm wins, the
 * select_lost callback stops the timer; otherwise timer fires normally. */
static inline Nova_ChanReader* Nova_Time_after(nova_int ms) {
    Nova_ChannelPair pair = nova_channel_new(1);
    /* Plan 44.1 R8: NOT nova_alloc — NovaAfterState is owned by libuv
     * (lifetime = from this call до _nova_after_close_cb), so it must never be [INV-PROPERTY: spec_tests/conformance/standalone/p1487_after_writer_rooted.nv]
     * collected while the timer is pending.
     *
     * 221.1 #1487: UNCOLLECTABLE, not raw malloc. `st->tx` is the channel's
     * writer, a separate nova_alloc'd object; the channel state does not point
     * back to it, and the caller keeps only the READER. A malloc block is not
     * scanned by Boehm, so while the timer was pending the writer was held by
     * nothing the collector sees -- collected, its memory reused, and
     * `_nova_after_timer_cb` then wrote through a dangling `st->tx`.
     * GC_malloc_uncollectable keeps the lifetime explicit (freed in
     * _nova_after_close_cb, as before) AND makes the block a scanned root,
     * the same pattern as the sync-primitive TLF handles and nova_gc_pin.
     * nova_alloc_uncollectable aborts itself on OOM. */
    NovaAfterState* st = (NovaAfterState*)nova_alloc_uncollectable(sizeof(NovaAfterState));
    st->tx = pair.tx;
    nova_aint_init(&st->claimed, 0);
    st->cancel_token_ref = NULL;
    st->cancel_slot      = -1;
    st->metrics_alive    = false;
    int rc = uv_timer_init(nova_current_loop(), &st->timer);
    if (rc != 0) {
        fprintf(stderr, "nova: Nova_Time_after: uv_timer_init failed: %s\n",
                uv_strerror(rc));
        abort();
    }
    st->timer.data = st;
    /* Plan 44.1 Ф.2 B7: register cleanup hook on the channel state. */
    pair.rx->state->on_select_lost = _nova_after_on_select_lost;
    pair.rx->state->cleanup_data   = st;
    /* Plan 65 Ф.10/Ф.11: register with bound CancelToken (if any) +
     * tick alloc counter. Counters are always maintained. */
    __atomic_fetch_add(&_nova_timer_stats.alloc_total, 1, __ATOMIC_RELAXED);
    __atomic_fetch_add(&_nova_timer_stats.alloc_active, 1, __ATOMIC_RELAXED);
    {
        /* Relaxed CAS-max: rolling maximum, races only lose a smaller
         * candidate to a larger one — never a torn value. */
        int64_t cur = __atomic_load_n(&_nova_timer_stats.longest_pending_ms,
                                      __ATOMIC_RELAXED);
        while ((int64_t)ms > cur &&
               !__atomic_compare_exchange_n(&_nova_timer_stats.longest_pending_ms,
                                            &cur, (int64_t)ms, 0,
                                            __ATOMIC_RELAXED, __ATOMIC_RELAXED)) {
        }
    }
    st->metrics_alive = true;
    /* Discover bound cancel-token via TLS-current scope's reverse pointer. */
    if (_nova_active_scope && _nova_active_scope->bound_token) {
        NovaCancelToken* tok = (NovaCancelToken*)_nova_active_scope->bound_token;
        int slot = nova_cancel_token_register_resource(
            tok, st, _nova_after_cancel_resource_cb);
        /* slot == -1 means token was already cancelled — callback was
         * invoked immediately, which claimed the teardown and closed the
         * handle. Caller still gets a (closed) reader — recv() returns
         * None. */
        if (slot >= 0) {
            st->cancel_token_ref = tok;
            st->cancel_slot      = slot;
        }
    }
    uint64_t delay = ms > 0 ? (uint64_t)ms : 1;
    rc = nova_timer_start_rel(&st->timer, _nova_after_timer_cb, delay);
    if (rc != 0) {
        fprintf(stderr, "nova: Nova_Time_after: uv_timer_start failed: %s\n",
                uv_strerror(rc));
        uv_close((uv_handle_t*)&st->timer, NULL);
        abort();
    }
    return pair.rx;
}

/* ── Plan 65: ChanReader.close_after(Duration) — D94 revision ───── */
/*
 * Plan 65 Ф.2 (2026-05-18): replaces Time.after(ms) — provides type-safe
 * Duration argument + ns-precision semantics. Same internal libuv timer
 * implementation as Nova_Time_after but with explicit corner-case handling:
 *
 *   - nanos < 0   → panic (R4)
 *   - nanos == 0  → fast-path: return an already-closed reader, no timer
 *                   allocation (R5)
 *   - 0 < nanos < 1_000_000  (sub-ms) → round up to 1ms (R6; libuv
 *                   granularity = ms)
 *   - nanos >= 1_000_000 → round up to nearest ms (R6 — never round down
 *                   to a shorter wait than user requested)
 *
 * Honest defer (Plan 65 Ф.0 audit): AD7 finalizer-on-GC-drop is not wired
 * in this revision. NovaAfterState ownership is identical to Nova_Time_after
 * (raw malloc, freed by libuv close callback). True GC-driven cleanup
 * requires project-wide Boehm GC_REGISTER_FINALIZER which is not yet in
 * place — tracked as [M-chanreader-gc-finalizer] in docs/dev/simplifications.md.
 */
static inline Nova_ChanReader* nova_chan_reader_close_after_ns(int64_t nanos) {
    if (nanos < 0) {
        fprintf(stderr,
            "nova: ChanReader.close_after: negative duration %lld ns\n",
            (long long)nanos);
        abort();
    }
    if (nanos == 0) {
        /* R5 fast-path: produce an already-closed reader without allocating
         * any libuv timer. Channel.cap=1, then close the writer end —
         * subsequent recv() on the reader returns None idempotently. */
        Nova_ChannelPair pair = nova_channel_new(1);
        nova_chan_writer_close(pair.tx);
        return pair.rx;
    }
    /* Plan 65 Ф.10 mock-time path (AD6): if user has bound a Time handler
     * (e.g. testing.fixed_ms or mut_clock), routes through handler's sleep
     * so virtual-clock advance happens synchronously. After mock-sleep
     * returns we deliver an already-closed reader — recv()/select observe
     * the timer as fired-now. Deterministic and zero-libuv-cost in tests.
     *
     * Trade-off vs Tokio pause/advance: our model is purely synchronous —
     * we do not retain the timer to honor a later Time.advance call from
     * a peer fiber. For per-fiber sequential mock-time (the common test
     * pattern) this is correct; for concurrent-mock fixtures we would need
     * a virtual-clock registry (Plan 66 scope).
     *
     * Real-clock path runs only when handler is unbound. */
    if (_nova_handler_Time) {
        /* Plan 175 Ф.3 (D316 typed retype): vtable's `sleep` slot wire is
         * raw int64 NANOSECONDS now (was milliseconds pre-Ф.3) — pass
         * `nanos` straight through, no lossy ms-rounding at this layer.
         * (A handler literal's `sleep(d Duration)` body sees a proper
         * Duration — codegen's install-time marshalling thunk, see
         * emit_c.rs emit_handler_lit's Time-specific branch, wraps this
         * raw value back into `{nanos: ...}` before calling the user body;
         * any internal ms-rounding — e.g. mut_clock's virtual clock — now
         * happens THERE, not in this hand-written caller.) Most mock
         * handlers ignore the actual value (fixed_ms) or advance virtual
         * clock by it (mut_clock). */
        int64_t nanos_mock = nanos > 0 ? nanos : 1;
        _nova_handler_Time->sleep(_nova_handler_Time->ctx, nanos_mock);
        Nova_ChannelPair pair = nova_channel_new(1);
        nova_chan_writer_close(pair.tx);
        return pair.rx;
    }
    /* Round up to ms (libuv granularity) — never round down so we never
     * fire earlier than the caller requested. */
    int64_t ms = (nanos + 999999) / 1000000;
    /* uv_timer_start uses uint64_t ms; clamp to avoid wrap. Anything
     * larger than i64-max ms is multi-billion-year and pathological. */
    if (ms < 1) ms = 1;
    return Nova_Time_after((nova_int)ms);
}

/* ── Plan 244 Ф.2: callback timer for `ChanRx.close_after` of
 * std.concurrency.nvchan ───────────────────────────────────────────────
 *
 * The Nova-level channel needs what Nova_Time_after gives the intrinsic
 * one: a libuv timer that runs with NO fiber. This primitive knows nothing
 * about channels — it calls a `fn() -> ()` closure once, on the loop
 * thread, and frees itself. Everything else (the channel, the closed
 * state, the select-arm cleanup) lives in nvchan.nv.
 *
 * Lifecycle, the same contract as Nova_Time_after's claim flag:
 *   nova_fn_nvchan_after(nanos, cb)  arm; nanos < 0 aborts; rounds UP to ms
 *   fire                              runs cb once, then closes the handle
 *   nova_fn_nvchan_after_cancel(h)   stop a timer that has not fired
 *
 * [221.1 №TBD-a/b, the 376 class] two defects fixed here, symmetric to the
 * early-deadline fix (4cf7c9fb2):
 *
 *  1. fire and cancel raced on a PLAIN `bool stopped`: both did
 *     check-and-set non-atomically, so a cancel on a worker and a fire on
 *     the loop could both pass the check and both issue uv_close — a
 *     double close of one handle (endgame-list corruption in release
 *     builds, the 376 SIGSEGV signature). `claimed` is now nova_atomic_int
 *     and the CAS 0->1 winner is the SINGLE teardown owner; a fire that
 *     loses runs no cb and closes nothing (cancel's deferred close owns
 *     the handle).
 *
 *  2. cancel-after-fire was a use-after-free: the close callback freed the
 *     whole block, while the Nova side keeps the handle as a raw `int`
 *     and cancel is documented idempotent — it read `stopped` from freed
 *     memory. Ownership is now split exactly like NovaEarlyDl /
 *     NovaEarlyDlTimer: the SEMANTIC half (NovaAfterCb: cb + claimed) is
 *     collectable and stays alive as long as the user's handle value does
 *     (the collector is conservative and the scanned uncollectable core
 *     points back to it while the handle lives in libuv hands); the
 *     LIBUV-FACING half (NovaAfterCbCore: uv_timer_t + back-pointer) is
 *     uncollectable and freed exactly once, by its own close callback. */
typedef struct NovaAfterCbCore NovaAfterCbCore;

typedef struct NovaAfterCb {
    NovaClosBase     cb;
    nova_atomic_int  claimed;   /* CAS 0->1: single fire-or-cancel teardown */
    NovaAfterCbCore* core;
} NovaAfterCb;

struct NovaAfterCbCore {
    uv_timer_t   timer;         /* MUST stay first: close_cb gets &timer */
    NovaAfterCb* st;
};

static void nova_after_cb_close(uv_handle_t* h) {
    /* Frees ONLY the libuv-facing half, on the owning loop thread, exactly
     * once (only the CAS winner routes a close). The semantic half is
     * collectable and may still be read by a later idempotent cancel. */
    nova_free_uncollectable((NovaAfterCbCore*)h);
}

static void nova_after_cb_fire(uv_timer_t* h) {
    NovaAfterCbCore* core = (NovaAfterCbCore*)h;
    NovaAfterCb* st = core->st;
    int32_t expect = 0;
    if (nova_aint_cas(&st->claimed, &expect, 1)) {
        ((void (*)(void*))st->cb.fn)(st->cb.env);
        /* uv_close implies uv_timer_stop (uv__timer_close). */
        uv_close((uv_handle_t*)&core->timer, nova_after_cb_close);
    }
    /* CAS lost: cancel claimed the teardown and deferred exactly one
     * uv_close to this loop — closing here would double-close. */
}

/* `extern "nova" fn nvchan_after(nanos i64, cb fn() -> ()) -> int`:
 * returns the handle (0 on a failed arm — nothing to cancel later). */
static inline nova_int nova_fn_nvchan_after(nova_int nanos, NovaClosBase* cb) {
    if (nanos < 0) {
        fprintf(stderr, "nova: ChanRx.close_after: negative duration %lld ns\n",
                (long long)nanos);
        abort();
    }
    NovaAfterCb* st = (NovaAfterCb*)nova_alloc(sizeof(NovaAfterCb));
    NovaAfterCbCore* core = (NovaAfterCbCore*)nova_alloc_uncollectable(sizeof *core);
    core->st = st;
    st->core = core;
    st->cb = *cb;
    nova_aint_init(&st->claimed, 0);
    int rc = uv_timer_init(nova_current_loop(), &core->timer);
    if (rc != 0) {
        fprintf(stderr, "nova: nvchan_after: uv_timer_init failed: %s\n",
                uv_strerror(rc));
        nova_free_uncollectable(core);
        return 0;
    }
    int64_t ms = (nanos + 999999) / 1000000;
    if (ms < 1) ms = 1;
    rc = nova_timer_start_rel(&core->timer, nova_after_cb_fire, (uint64_t)ms);
    if (rc != 0) {
        fprintf(stderr, "nova: nvchan_after: uv_timer_start failed: %s\n",
                uv_strerror(rc));
        uv_close((uv_handle_t*)&core->timer, nova_after_cb_close);
        return 0;
    }
    return (nova_int)(intptr_t)st;
}

/* `extern "nova" fn nvchan_after_cancel(h int)`. Idempotent — safe after
 * the timer fired and closed: `st` is collectable and outlives the user's
 * handle value, `claimed` says the teardown already has an owner. The
 * handle may live on another worker's loop: route the close there
 * (Plan 83.10.2, as Nova_Time_after). */
static inline nova_unit nova_fn_nvchan_after_cancel(nova_int h) {
    if (h == 0) return NOVA_UNIT;
    NovaAfterCb* st = (NovaAfterCb*)(intptr_t)h;
    int32_t expect = 0;
    if (nova_aint_cas(&st->claimed, &expect, 1)) {
        nova_loop_defer_close(st->core->timer.loop,
                              (uv_handle_t*)&st->core->timer,
                              nova_after_cb_close);
    }
    return NOVA_UNIT;
}

/* ── Plan 244 Ф.2: per-fiber pool of nvchan `select` waiters ────────────
 *
 * A `select` allocates one waiter per arm and throws it away; in a hot
 * loop that is the bulk of its cost. The waiters go back to the fiber that
 * ran the `select` (`NovaSpawnCtxBase::_nova_select_pool`, fibers.h) and
 * are taken again by its next one. Typed in the `.nv` layer; here a waiter
 * is an opaque pointer and the caller names its kind with a stable `key`
 * (the emitter's hash of the waiter's monomorphic type — receive and send
 * waiters of one element type differ).
 *
 *   nova_fn_nvchan_pool_take(key)   pop a waiter of that kind, or NULL
 *   nova_fn_nvchan_pool_give(k, p)  push it back (dropped when the pool is
 *                                    full or the caller is not a fiber)
 *
 * Outside a fiber (the main thread) take yields nothing and give drops
 * the waiter: the caller allocates, as before the pool. The table is
 * allocated on the first give — only fibers that run a `select` own one.
 * Single-owner by construction: a context is touched only by its running
 * fiber, so there is no lock. [INV-PROPERTY] What the caller must
 * guarantee before a give: the waiter is unlinked from its channel and
 * holds no slot, channel or payload reference (the `.nv` layer's `leave`
 * does exactly that before it gives the waiter back). */
#define NOVA_SELECT_POOL_ROWS 8    /* waiter kinds per fiber */
#define NOVA_SELECT_POOL_CAP  16   /* waiters of one kind per fiber */

typedef struct {
    intptr_t key;
    int      count;
    void*    items[NOVA_SELECT_POOL_CAP];
} NovaSelectPoolRow;

typedef struct NovaSelectResultFrame {
    struct NovaSelectResultFrame* parent;
    void* data;
    size_t capacity;
} NovaSelectResultFrame;

typedef struct {
    NovaSelectPoolRow rows[NOVA_SELECT_POOL_ROWS];
    /* Separate from waiter kinds and statistics. The fiber's rooted context
     * retains active result frames even when its stack is not scanned. */
    NovaSelectResultFrame* result_active;
    NovaSelectResultFrame* result_idle;
    struct NovaSelectReceiveRegistration* catalogue_idle;
} NovaSelectPool;

extern nova_atomic_int _nova_select_pool_takes;
extern nova_atomic_int _nova_select_pool_misses;

static inline NovaSelectPool* nova_select_pool_of_running(void) {
    mco_coro* co = mco_running();
    if (!co) return NULL;               /* main thread: no fiber context */
    return (NovaSelectPool*)((NovaSpawnCtxBase*)mco_get_user_data(co))->_nova_select_pool;
}

static inline NovaSelectPool* nova_select_pool_ensure(mco_coro* co) {
    NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);
    if (!base->_nova_select_pool) {
        base->_nova_select_pool = nova_alloc(sizeof(NovaSelectPool));
    }
    return (NovaSelectPool*)base->_nova_select_pool;
}

/* The emitter supplies a nonempty result frame with ordinary C object
 * alignment. The ordinary thread uses its scanned stack. Fiber storage lives on the
 * GC heap and is rooted by result_active; the frame remains active through
 * unlink and the selected arm's use of the payload, including unwind.
 * nova_alloc has the same maximum alignment guarantee as malloc. */
static inline void* nova_nvchan_result_enter(void* stack, size_t size) {
    if (!size) {
        fputs("nova: empty select result frame\n", stderr);
        abort();
    }
    mco_coro* co = mco_running();
    if (!co) return stack;

    NovaSelectPool* pool = nova_select_pool_ensure(co);
    NovaSelectResultFrame* frame = pool->result_idle;
    pool->result_idle = NULL;
    if (!frame) {
        frame = (NovaSelectResultFrame*)nova_alloc(sizeof(*frame));
    }
    if (frame->capacity < size) {
        frame->data = nova_alloc(size);
        frame->capacity = size;
    }
    frame->parent = pool->result_active;
    pool->result_active = frame;
    return frame->data;
}

/* Called in LIFO order after every registered arm has been unlinked. */
static inline nova_unit nova_nvchan_result_leave(void* data) {
    NovaSelectPool* pool = nova_select_pool_of_running();
    if (!pool) return NOVA_UNIT;

    NovaSelectResultFrame* frame = pool->result_active;
    if (!frame || frame->data != data) {
        fputs("nova: select result frame released out of order\n", stderr);
        abort();
    }
    memset(frame->data, 0, frame->capacity);
    pool->result_active = frame->parent;
    frame->parent = NULL;
    if (!pool->result_idle || pool->result_idle->capacity < frame->capacity) {
        pool->result_idle = frame;
    }
    return NOVA_UNIT;
}

/* Slow receive registrations contain only the numeric key on the channel
 * side. The runtime keeps the frame rooted independently of the fiber stack.
 * The catalogue lock is acquired from a channel mutex, never the reverse. */
typedef enum {
    NOVA_SELECT_ARM_NEW,
    NOVA_SELECT_ARM_LINKED,
    NOVA_SELECT_ARM_RETIRED,
} NovaSelectReceiveArmState;

typedef struct {
    size_t offset;
    size_t size;
    const char* type;
    NovaSelectReceiveArmState state;
    bool send;
} NovaSelectReceiveArm;

typedef struct {
    nova_int* state;
    NovaFiberQueue* scope;
    int slot;
    nova_int* dead;
    nova_int* arms;
} NovaSelectReceiveArbiter;

typedef struct NovaSelectReceiveRegistration {
    struct NovaSelectReceiveRegistration* next;
    uint64_t id;
    uint64_t generation;
    void* frame;
    size_t arm_count;
    size_t capacity;
    NovaSelectReceiveArbiter arbiter;
    bool published;
    NovaSelectReceiveArm arms[];
} NovaSelectReceiveRegistration;

enum { NOVA_SELECT_RECEIVE_BUCKETS = 64 };
extern NovaSelectReceiveRegistration* _nova_select_receive[NOVA_SELECT_RECEIVE_BUCKETS];
extern nova_atomic_int _nova_select_receive_lock;
extern uint64_t _nova_select_receive_generation;
void nova_select_receive_register_gc_root(void);

typedef enum {
    NOVA_SELECT_RECEIVE_OK,
    NOVA_SELECT_RECEIVE_STALE,
    NOVA_SELECT_RECEIVE_BAD_ARM,
    NOVA_SELECT_RECEIVE_BAD_TYPE,
    NOVA_SELECT_RECEIVE_NOT_LINKED,
    NOVA_SELECT_RECEIVE_ALREADY_LINKED,
    NOVA_SELECT_RECEIVE_RETIRED,
    NOVA_SELECT_RECEIVE_ALREADY_PUBLISHED,
    NOVA_SELECT_RECEIVE_NOT_RESERVED,
    NOVA_SELECT_RECEIVE_BUSY,
} NovaSelectReceiveStatus;

static inline void nova_select_receive_lock(void) {
    for (;;) {
        int32_t expected = 0;
        if (nova_aint_cas(&_nova_select_receive_lock, &expected, 1)) return;
        _nova_cpu_yield();
    }
}

static inline void nova_select_receive_unlock(void) {
    nova_aint_store(&_nova_select_receive_lock, 0);
}

/* The caller holds the catalogue lock. A bucket contains at most one live
 * registration for a given id, regardless of its generation. */
static inline NovaSelectReceiveRegistration** nova_select_receive_find(uint64_t id) {
    NovaSelectReceiveRegistration** at = &_nova_select_receive[id % NOVA_SELECT_RECEIVE_BUCKETS];
    while (*at && (*at)->id != id) at = &(*at)->next;
    return at;
}

/* The generated arm descriptors use a canonical type name, plus the
 * resolved C size and offset. Copy them so the catalogue owns its metadata. */
static inline NovaSelectReceiveStatus nova_select_receive_open(
        uint64_t id, void* frame, size_t frame_size,
        const NovaSelectReceiveArm* arms, size_t count, uint64_t* generation,
        NovaSelectReceiveArbiter arbiter) {
    if (!frame || !arms || !count || !generation || !arbiter.state ||
        count > INT64_MAX / 2 ||
        count > (SIZE_MAX - sizeof(NovaSelectReceiveRegistration)) / sizeof(*arms))
        return NOVA_SELECT_RECEIVE_BAD_ARM;
    for (size_t i = 0; i < count; ++i) {
        const NovaSelectReceiveArm* arm = &arms[i];
        if (arm->size && (!arm->type || arm->offset > frame_size ||
                          arm->size > frame_size - arm->offset))
            return NOVA_SELECT_RECEIVE_BAD_ARM;
    }
    mco_coro* co = mco_running();
    NovaSelectPool* pool = co ? nova_select_pool_ensure(co) : NULL;
    NovaSelectReceiveRegistration* registration = pool ? pool->catalogue_idle : NULL;
    if (registration && registration->capacity >= count) {
        pool->catalogue_idle = NULL;
        nova_aint_inc(&_nova_select_pool_takes);
    } else {
        registration = (NovaSelectReceiveRegistration*)nova_alloc(
            sizeof(*registration) + count * sizeof(*arms));
        registration->capacity = count;
        nova_aint_inc(&_nova_select_pool_misses);
    }
    registration->next = NULL;
    registration->id = id;
    registration->frame = frame;
    registration->arm_count = count;
    registration->arbiter = arbiter;
    registration->published = false;
    for (size_t i = 0; i < count; ++i) {
        registration->arms[i] = arms[i];
        registration->arms[i].state = NOVA_SELECT_ARM_NEW;
    }

    nova_select_receive_lock();
    nova_select_receive_register_gc_root();
    NovaSelectReceiveRegistration** at = nova_select_receive_find(id);
    NovaSelectReceiveStatus status = NOVA_SELECT_RECEIVE_BUSY;
    if (!*at && _nova_select_receive_generation != UINT64_MAX) {
        registration->generation = ++_nova_select_receive_generation;
        *generation = registration->generation;
        *at = registration;
        status = NOVA_SELECT_RECEIVE_OK;
    }
    nova_select_receive_unlock();
    return status;
}

static inline bool nova_select_receive_type_matches(
        const NovaSelectReceiveArm* target, const char* type, size_t size) {
    return target->size == size && (!size || (type && !strcmp(target->type, type)));
}

/* Check the channel's concrete element type before installing the waiter.
 * The channel must keep its own mutex from this call through list insertion. */
static inline NovaSelectReceiveStatus nova_select_link(
        uint64_t id, uint64_t generation, size_t arm, const char* type, size_t size, bool send) {
    nova_select_receive_lock();
    NovaSelectReceiveRegistration* registration = *nova_select_receive_find(id);
    NovaSelectReceiveStatus status = NOVA_SELECT_RECEIVE_STALE;
    if (registration && registration->generation == generation) {
        status = NOVA_SELECT_RECEIVE_BAD_ARM;
        if (arm < registration->arm_count) {
            NovaSelectReceiveArm* target = &registration->arms[arm];
            if (target->state == NOVA_SELECT_ARM_RETIRED) {
                status = NOVA_SELECT_RECEIVE_RETIRED;
            } else if (target->state == NOVA_SELECT_ARM_LINKED) {
                status = NOVA_SELECT_RECEIVE_ALREADY_LINKED;
            } else if (target->send != send || !nova_select_receive_type_matches(target, type, size)) {
                status = NOVA_SELECT_RECEIVE_BAD_TYPE;
            } else {
                target->state = NOVA_SELECT_ARM_LINKED;
                status = NOVA_SELECT_RECEIVE_OK;
            }
        }
    }
    nova_select_receive_unlock();
    return status;
}

static inline NovaSelectReceiveStatus nova_select_receive_link(
        uint64_t id, uint64_t generation, size_t arm, const char* type, size_t size) {
    return nova_select_link(id, generation, arm, type, size, false);
}

static inline NovaSelectReceiveStatus nova_select_receive_unlink(
        uint64_t id, uint64_t generation, size_t arm) {
    nova_select_receive_lock();
    NovaSelectReceiveRegistration* registration = *nova_select_receive_find(id);
    NovaSelectReceiveStatus status = NOVA_SELECT_RECEIVE_STALE;
    if (registration && registration->generation == generation) {
        status = NOVA_SELECT_RECEIVE_BAD_ARM;
        if (arm < registration->arm_count) {
            NovaSelectReceiveArm* target = &registration->arms[arm];
            if (target->state != NOVA_SELECT_ARM_LINKED) {
                status = NOVA_SELECT_RECEIVE_NOT_LINKED;
            } else {
                target->state = NOVA_SELECT_ARM_RETIRED;
                status = NOVA_SELECT_RECEIVE_OK;
            }
        }
    }
    nova_select_receive_unlock();
    return status;
}

/* Ready probes and linked publishers elect on the same word. A linked
 * publisher must retain its channel mutex through reservation and completion. */
static inline NovaSelectReceiveStatus nova_select_receive_claim(
        uint64_t id, uint64_t generation, size_t arm) {
    nova_select_receive_lock();
    NovaSelectReceiveRegistration* registration = *nova_select_receive_find(id);
    NovaSelectReceiveStatus status = NOVA_SELECT_RECEIVE_STALE;
    if (registration && registration->generation == generation) {
        status = NOVA_SELECT_RECEIVE_BAD_ARM;
        if (arm < registration->arm_count) {
            if (registration->arms[arm].state != NOVA_SELECT_ARM_LINKED) {
                status = NOVA_SELECT_RECEIVE_NOT_LINKED;
            } else {
                nova_int pending = -1;
                status = __atomic_compare_exchange_n(registration->arbiter.state, &pending,
                    2 * (nova_int)arm, false, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST)
                    ? NOVA_SELECT_RECEIVE_OK : NOVA_SELECT_RECEIVE_BUSY;
            }
        }
    }
    nova_select_receive_unlock();
    return status;
}

static inline NovaSelectReceiveStatus nova_select_receive_retry(
        uint64_t id, uint64_t generation, size_t arm) {
    nova_select_receive_lock();
    NovaSelectReceiveRegistration* registration = *nova_select_receive_find(id);
    NovaSelectReceiveStatus status = NOVA_SELECT_RECEIVE_STALE;
    if (registration && registration->generation == generation) {
        status = NOVA_SELECT_RECEIVE_BAD_ARM;
        if (arm < registration->arm_count) {
            if (registration->arms[arm].state != NOVA_SELECT_ARM_LINKED) {
                status = NOVA_SELECT_RECEIVE_NOT_LINKED;
            } else {
                nova_int reserved = 2 * (nova_int)arm;
                status = __atomic_compare_exchange_n(registration->arbiter.state, &reserved, -1,
                    false, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST)
                    ? NOVA_SELECT_RECEIVE_OK : NOVA_SELECT_RECEIVE_NOT_RESERVED;
            }
        }
    }
    nova_select_receive_unlock();
    return status;
}

/* Complete a reserved arm by publishing its typed payload. A failed
 * validation changes neither the destination nor the arbiter. The caller
 * must finish or release its reservation before releasing the channel mutex. */
static inline NovaSelectReceiveStatus nova_select_receive_write_checked(
        uint64_t id, uint64_t generation, size_t arm, const char* type,
        const void* value, size_t size, bool linked_type, bool send) {
    nova_select_receive_lock();
    NovaSelectReceiveRegistration* registration = *nova_select_receive_find(id);
    NovaSelectReceiveStatus status = NOVA_SELECT_RECEIVE_STALE;
    NovaFiberQueue* scope = NULL;
    int slot = -1;
    if (registration && registration->generation == generation) {
        status = NOVA_SELECT_RECEIVE_BAD_ARM;
        if (arm < registration->arm_count) {
            const NovaSelectReceiveArm* target = &registration->arms[arm];
            nova_int reserved = 2 * (nova_int)arm;
            if (target->state != NOVA_SELECT_ARM_LINKED) {
                status = NOVA_SELECT_RECEIVE_NOT_LINKED;
            } else if (target->send != send ||
                       (!send && ((size && !value) ||
                           (linked_type ? target->size != size :
                               !nova_select_receive_type_matches(target, type, size))))) {
                status = NOVA_SELECT_RECEIVE_BAD_TYPE;
            } else if (registration->published) {
                status = NOVA_SELECT_RECEIVE_ALREADY_PUBLISHED;
            } else if (__atomic_load_n(registration->arbiter.state, __ATOMIC_SEQ_CST) != reserved) {
                status = NOVA_SELECT_RECEIVE_NOT_RESERVED;
            } else {
                unsigned char* payload = (unsigned char*)registration->frame + target->offset;
                if (send) {
                    memset(payload, 0, target->size);
                } else if (size) {
                    memcpy(payload, value, size);
                }
                registration->published = true;
                scope = registration->arbiter.scope;
                slot = registration->arbiter.slot;
                __atomic_store_n(registration->arbiter.state, reserved + 1, __ATOMIC_SEQ_CST);
                status = NOVA_SELECT_RECEIVE_OK;
            }
        }
    }
    nova_select_receive_unlock();
    /* The publishing arm remains linked under its channel mutex. Even if
     * the selector observes the result without parking, it must acquire
     * that mutex to unlink before it can retire the frame or scope slot. */
    if (scope && slot >= 0) nova_sched_wake(scope, slot);
    return status;
}

static inline NovaSelectReceiveStatus nova_select_receive_write(
        uint64_t id, uint64_t generation, size_t arm, const char* type,
        const void* value, size_t size) {
    return nova_select_receive_write_checked(id, generation, arm, type, value, size, false, false);
}

/* Copy the selected send cell into caller-owned storage. A failed ring
 * insertion leaves the source cell intact for retry. */
static inline NovaSelectReceiveStatus nova_select_send_copy(
        uint64_t id, uint64_t generation, size_t arm, void* value, size_t size) {
    nova_select_receive_lock();
    NovaSelectReceiveRegistration* r = *nova_select_receive_find(id);
    NovaSelectReceiveStatus status = NOVA_SELECT_RECEIVE_STALE;
    if (r && r->generation == generation) {
        status = NOVA_SELECT_RECEIVE_BAD_ARM;
        if (arm < r->arm_count) {
            const NovaSelectReceiveArm* target = &r->arms[arm];
            if (target->state != NOVA_SELECT_ARM_LINKED) {
                status = NOVA_SELECT_RECEIVE_NOT_LINKED;
            } else if (!target->send || target->size != size || (size && !value)) {
                status = NOVA_SELECT_RECEIVE_BAD_TYPE;
            } else if (__atomic_load_n(r->arbiter.state, __ATOMIC_SEQ_CST) != 2 * (nova_int)arm) {
                status = NOVA_SELECT_RECEIVE_NOT_RESERVED;
            } else {
                if (size) memcpy(value, (unsigned char*)r->frame + target->offset, size);
                status = NOVA_SELECT_RECEIVE_OK;
            }
        }
    }
    nova_select_receive_unlock();
    return status;
}

static inline NovaSelectReceiveStatus nova_select_receive_close(uint64_t id, uint64_t generation) {
    nova_select_receive_lock();
    NovaSelectReceiveRegistration** at = nova_select_receive_find(id);
    NovaSelectReceiveRegistration* registration = *at;
    NovaSelectReceiveStatus status = NOVA_SELECT_RECEIVE_STALE;
    if (registration && registration->generation == generation) {
        status = NOVA_SELECT_RECEIVE_OK;
        for (size_t i = 0; i < registration->arm_count; ++i) {
            if (registration->arms[i].state == NOVA_SELECT_ARM_LINKED) {
                status = NOVA_SELECT_RECEIVE_BUSY;
                break;
            }
        }
        if (status == NOVA_SELECT_RECEIVE_OK) {
            *at = registration->next;
            registration->next = NULL;
            registration->frame = NULL;
            registration->arbiter = (NovaSelectReceiveArbiter){0};
        }
    }
    nova_select_receive_unlock();
    if (status == NOVA_SELECT_RECEIVE_OK) {
        NovaSelectPool* pool = nova_select_pool_of_running();
        if (pool && (!pool->catalogue_idle ||
                     pool->catalogue_idle->capacity < registration->capacity)) {
            pool->catalogue_idle = registration;
        }
    }
    return status;
}

static inline nova_unit nova_select_receive_close_if_open(nova_int id, nova_int generation) {
    if (generation != 0 && nova_select_receive_close(id, generation) != NOVA_SELECT_RECEIVE_OK) {
        fputs("nova: select catalogue closed with live receive arms\n", stderr);
        abort();
    }
    return NOVA_UNIT;
}

/* Private compiler/stdlib ABI. Status mismatches indicate a broken lowering,
 * not a normal select miss. No pointer into a registered frame is returned. */
extern nova_int nvchan_catalogue_link(nova_int id, nova_int gen, nova_int arm, const nova_byte* type, nova_int size);
extern nova_int nvchan_catalogue_link_send(nova_int id, nova_int gen, nova_int arm, const nova_byte* type, nova_int size);
extern nova_int nvchan_catalogue_copy_send(nova_int id, nova_int gen, nova_int arm, nova_byte* value, nova_int size);
extern nova_int nvchan_catalogue_publish_send(nova_int id, nova_int gen, nova_int arm);
extern nova_int nvchan_catalogue_unlink(nova_int id, nova_int gen, nova_int arm);
extern nova_bool nvchan_catalogue_claim(nova_int id, nova_int gen, nova_int arm);
extern nova_int nvchan_catalogue_retry(nova_int id, nova_int gen, nova_int arm);
extern nova_int nvchan_catalogue_write(nova_int id, nova_int gen, nova_int arm, const nova_byte* value, nova_int size);
extern nova_int nvchan_catalogue_dead(nova_int id, nova_int gen, nova_int arm);

/* Observability for the acceptance fixture: how many takes were served
 * from a pool and how many found nothing (the caller allocated). One copy
 * per PROGRAM: defined in runtime.c, declared here. A `static` definition
 * in this header would give every TU its own pair — and the test runner
 * splits a large CU into `<stem>_partK.c` TUs, so a `select` in one part
 * and the stat read in another would see disjoint counters (a falsely red
 * nvchan_select_pool under the mega-CU). */
static inline nova_int nova_fn_nvchan_pool_stat_takes(void) {
    return (nova_int)nova_aint_load(&_nova_select_pool_takes);
}

static inline nova_int nova_fn_nvchan_pool_stat_misses(void) {
    return (nova_int)nova_aint_load(&_nova_select_pool_misses);
}

static inline void* nova_fn_nvchan_pool_take(nova_int key) {
    NovaSelectPool* pool = nova_select_pool_of_running();
    if (!pool) {
        nova_aint_inc(&_nova_select_pool_misses);
        return NULL;
    }
    for (int i = 0; i < NOVA_SELECT_POOL_ROWS; i++) {
        NovaSelectPoolRow* r = &pool->rows[i];
        if (r->key == (intptr_t)key && r->count > 0) {
            void* p = r->items[--r->count];
                            r->items[r->count] = NULL;
            nova_aint_inc(&_nova_select_pool_takes);
            return p;
        }
    }
    nova_aint_inc(&_nova_select_pool_misses);
    return NULL;
}

static inline nova_unit nova_fn_nvchan_pool_give(nova_int key, void* node) {
    if (!node) return NOVA_UNIT;
    mco_coro* co = mco_running();
    if (!co) return NOVA_UNIT;                    /* not a fiber: nothing to keep it */
    NovaSelectPool* pool = nova_select_pool_ensure(co);
    NovaSelectPoolRow* free_row = NULL;
    for (int i = 0; i < NOVA_SELECT_POOL_ROWS; i++) {
        NovaSelectPoolRow* r = &pool->rows[i];
        if (r->count > 0 && r->key == (intptr_t)key) {
            if (r->count < NOVA_SELECT_POOL_CAP) r->items[r->count++] = node;
            return NOVA_UNIT;
        }
        if (r->count == 0) free_row = r;   /* empty: reusable for any kind */
    }
    if (!free_row) return NOVA_UNIT;              /* too many waiter kinds on one fiber */
    free_row->key = (intptr_t)key;
    free_row->items[0] = node;
    free_row->count = 1;
    return NOVA_UNIT;
}

/* Plan 65 Ф.12.1 / D124: Monotonic.now() — runtime entry. Allocates a
 * Nova_Monotonic record on the GC heap with current uv_hrtime() nanos.
 *
 * Note: Nova_Monotonic is a Nova-side record-type emitted by the codegen
 * record schema; here we only know its layout is `struct { int64_t nanos; }`
 * (consistent with Nova_Duration / Nova_Timestamp). To stay independent
 * of codegen ordering, we cast via `int64_t` field-first access pattern. */
typedef struct { int64_t nanos; } Nova_MonotonicLayout;

static inline void* nova_monotonic_now_record(void) {
    Nova_MonotonicLayout* m = (Nova_MonotonicLayout*)nova_alloc(sizeof(Nova_MonotonicLayout));
    m->nanos = (int64_t)uv_hrtime();
    return (void*)m;
}

/* Plan 65 Ф.12.4 / D124: ChanReader.close_at(deadline Monotonic).
 *
 * Builds a timer-channel that closes at the given monotonic deadline.
 * Internally computes delta = deadline_ns - now_monotonic_ns(), clamps to
 * 0 if past, and delegates to nova_chan_reader_close_after_ns.
 *
 * Edge cases (Plan 65 Ф.12.4 spec):
 *   - past deadline (deadline < now)   → already-closed reader, no timer alloc
 *   - exactly now                       → ≤ 1 ms wait via close_after_ns(1000) round-up
 *   - future deadline overflow          → panic with explicit values
 *   - normal future                     → close_after_ns(delta)
 *
 * Overflow guard: deadline_ns must be representable as a positive delta
 * that doesn't exceed i64::MAX after subtraction. Practically the only
 * way to overflow is if `deadline = INT64_MAX` and `now > 0` — the
 * subtraction is safe, but we also explicitly reject deadlines that would
 * round-up past INT64_MAX milliseconds in the underlying close_after_ns
 * path. */
static inline Nova_ChanReader* nova_chan_reader_close_at_mono_ns(int64_t deadline_ns) {
    int64_t now = (int64_t)uv_hrtime();
    if (deadline_ns <= now) {
        /* Past or exactly-now: already-closed reader, no timer alloc. */
        Nova_ChannelPair pair = nova_channel_new(1);
        nova_chan_writer_close(pair.tx);
        return pair.rx;
    }
    int64_t delta = deadline_ns - now;
    /* Sanity check: delta should fit in i64; if deadline_ns came from
     * Monotonic.now() + some Duration, addition could have wrapped past
     * INT64_MAX. Detect via sign-flip check on delta. */
    if (delta < 0) {
        fprintf(stderr,
            "nova: ChanReader.close_at: deadline overflow "
            "(deadline=%lld ns, now=%lld ns, delta=%lld)\n",
            (long long)deadline_ns, (long long)now, (long long)delta);
        abort();
    }
    return nova_chan_reader_close_after_ns(delta);
}

/* Plan 65 Ф.11: timer stats accessor for Nova-level `Time.timer_stats()`.
 * Returns the current counters as a 5-int64 struct (matching the
 * Nova-side TimerStats record layout: alloc_total, alloc_active, fired,
 * cancelled, longest_pending_ms). */
typedef struct {
    int64_t alloc_total;
    int64_t alloc_active;
    int64_t fired;
    int64_t cancelled;
    int64_t longest_pending_ms;
} Nova_TimerStats;

static inline Nova_TimerStats nova_time_timer_stats(void) {
    Nova_TimerStats r;
    r.alloc_total        = __atomic_load_n(&_nova_timer_stats.alloc_total, __ATOMIC_RELAXED);
    r.alloc_active       = __atomic_load_n(&_nova_timer_stats.alloc_active, __ATOMIC_RELAXED);
    r.fired              = __atomic_load_n(&_nova_timer_stats.fired, __ATOMIC_RELAXED);
    r.cancelled          = __atomic_load_n(&_nova_timer_stats.cancelled, __ATOMIC_RELAXED);
    r.longest_pending_ms = __atomic_load_n(&_nova_timer_stats.longest_pending_ms, __ATOMIC_RELAXED);
    return r;
}

/* Plan 65 Ф.11 / Plan 175 Ф.1 (D316, Q1): Nova-level accessors for the
 * `TimerMetrics.timer_*()` read-only introspection effect. Split out of
 * `Time` (Plan 175 Ф.1) — the compiler dispatches
 * `TimerMetrics.timer_alloc_total()` etc. to these via the
 * effect_schemas["TimerMetrics"] registration (built from the .nv decl in
 * std/prelude/effects.nv). Direct-C dispatch (no vtable) — the `effect_
 * schemas["EffectName"]`-keyed dispatch path in emit_c.rs (`Nova_{Effect}_
 * {op}` C-name convention). `Mem` used to be a same-shaped example here
 * (`Nova_Mem_*`) but is no longer an effect (D76 amend,
 * [M-mem-effect-demote-to-namespace], 2026-08-01) — removed from
 * effects.h entirely, see the note left in its place there. */
static inline nova_int Nova_TimerMetrics_timer_alloc_total(void) {
    return (nova_int)__atomic_load_n(&_nova_timer_stats.alloc_total, __ATOMIC_RELAXED);
}
static inline nova_int Nova_TimerMetrics_timer_alloc_active(void) {
    return (nova_int)__atomic_load_n(&_nova_timer_stats.alloc_active, __ATOMIC_RELAXED);
}
static inline nova_int Nova_TimerMetrics_timer_fired(void) {
    return (nova_int)__atomic_load_n(&_nova_timer_stats.fired, __ATOMIC_RELAXED);
}
static inline nova_int Nova_TimerMetrics_timer_cancelled(void) {
    return (nova_int)__atomic_load_n(&_nova_timer_stats.cancelled, __ATOMIC_RELAXED);
}
static inline nova_int Nova_TimerMetrics_timer_longest_pending_ms(void) {
    return (nova_int)__atomic_load_n(&_nova_timer_stats.longest_pending_ms, __ATOMIC_RELAXED);
}

#ifdef __cplusplus
}
#endif

#endif /* NOVA_RT_CHANNELS_H */
