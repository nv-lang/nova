#ifndef NOVA_RT_SCHED_H
#define NOVA_RT_SCHED_H

#include <stdio.h>    /* fprintf — abort-path diagnostics (grow_state/get_state/park/gopark) */
#include <stdlib.h>   /* abort — invariant-violation fail-fast */
#include "test_park_door.h"  /* Vela W1: park-core test door state */
#include <time.h>     /* nanosleep — the test door's hold (fixtures only) */
/* Point 6 (the deferred-dispatch probe): while it is armed, the NEXT
 * dispatch tail of any wake holds its dispatch back (READY_DEFERRED) and
 * remembers the fiber; park_door_release() completes it -- the waker's
 * step after its unlock. It matches any (scope, slot) but the arming
 * fiber itself: the fixture wakes through its own primitive, and the
 * waker's own dispatches pass. */
#define NOVA_TEST_PARK_DOOR_DEFER_WAKE 6
#define NOVA_TEST_PARK_DOOR_PROCESS_EXIT 8
#define NOVA_TEST_PARK_DOOR_PROCESS_EXIT_CLAIMED (-8)
#define NOVA_TEST_PARK_DOOR_OBS_DEFERRED 32  /* a dispatch is being held */

/* Plan 22 Ф.3 (D93): нормативный park/wake API для блокирующих операций.
 *
 * Любая блокирующая операция в runtime'е (Time.sleep, Channel.recv,
 * socket-read, file-read) обязана использовать этот API:
 *
 *   1. register_pending(scope, slot, handle, stop_cb)
 *   2. park(scope, slot)
 *   3. (control returns when callback либо cancel сделал wake)
 *   4. unregister_pending(scope, slot)
 *   5. check cancel_requested → throw if cancelled
 *
 * Production: state — **lazy-allocated pointer-в-NovaFiberQueue**
 * (Вариант B). O(1) lookup через pointer-deref, нет cap'а на nested
 * scopes, память выделяется только когда реально park'аем. GC автоматически
 * освобождает state при сборке scope'а.
 *
 * Под M:N (Plan 23) — переход на per-worker scope-state, atomic operations
 * через одно слово статуса файбера и реестр ожидающих области (Vela В1/В2;
 * таблица переходов — в fibers.h, у NOVA_FIBER_STATE_IDLE).
 */

/* Подключается из nova_rt.h ПОСЛЕ fibers.h. Прямые deps:
 *   - NovaFiberQueue, NOVA_SCOPE_CAP — из fibers.h
 *   - NovaSchedState, NovaSchedStopCb — из fibers.h (typedef'нуты там)
 *   - nova_sched_find_state — из fibers.h (inline)
 *   - mco_running, mco_yield — из minicoro.h (через fibers.h)
 *   - nova_alloc — из alloc.h (через nova_rt.h)
 *   - nova_bool, fprintf, abort — из stdio.h/stdlib.h (через nova_rt.h)
 */

#ifdef __cplusplus
extern "C" {
#endif

/* ─── Park/wake state allocation ──────────────────────────────── */

/* Plan 22 Ф.7 / Plan 83-go-cmn Ф.1b: grow sched_state до new_cap.
 *
 * Ф.1b: NEVER realloc. Growth = ADD MISSING CHUNKS only. Existing chunks and
 * their elements are NEVER touched, so a concurrent reader holding
 * the address of a slot's element is never invalidated (this is what closes the torn-pointer
 * grow-vs-wake race — the old realloc + pointer-swap is deleted).
 *
 * BLOCKER 3 (concurrency): grow is NOT single-writer. nova_scope_alloc_slot
 * (fibers.h) holds slot_lock, but nova_fiber_spawn_into, nova_sched_get_state
 * and nova_sched_register_pending all grow WITHOUT slot_lock — two threads
 * can attempt to publish the SAME chunk index concurrently. We therefore
 * publish each chunk with a CAS (directory[c]: NULL → new_chunk). The CAS
 * winner's chunk becomes canonical; a loser frees its own freshly-allocated
 * chunk and uses the winner's. This makes chunk publication idempotent and
 * safe for concurrent growers without any lock. capacity is RELEASE-stored
 * AFTER all chunk pointers are published, so a reader observing slot<capacity
 * (with ACQUIRE in the accessor) is guaranteed to see a published, fully
 * zero-inited chunk. */
static inline void nova_sched_grow_state(NovaFiberQueue* scope, int new_cap) {
    if (!scope || !scope->sched_state) return;
    NovaSchedState* st = scope->sched_state;
    if (new_cap <= st->capacity) return;
    /* Round target up to a whole number of chunks (keeps the old capacity-
     * doubling spirit: capacity is always a multiple of CHUNK). */
    int cap = st->capacity > 0 ? st->capacity : NOVA_SCOPE_INITIAL_CAP;
    while (cap < new_cap) cap *= 2;
    int needed_chunks = ((cap - 1) >> NOVA_SCHED_CHUNK_SHIFT) + 1;
    if (needed_chunks > NOVA_SCHED_MAX_CHUNKS) {
        fprintf(stderr,
            "nova: nova_sched_grow_state: scope slot count exceeds ceiling "
            "(%d chunks > %d max = %d slots)\n",
            needed_chunks, NOVA_SCHED_MAX_CHUNKS,
            NOVA_SCHED_MAX_CHUNKS * NOVA_SCHED_CHUNK);
        abort();
    }
    /* Allocate + zero-init + CAS-publish any chunk index that is not yet
     * published. We scan the whole [0, needed_chunks) range (not just from the
     * current chunk count) so concurrent growers converge regardless of who
     * published which index first. */
    for (int c = 0; c < needed_chunks; c++) {
        if (__atomic_load_n(&st->parked_co_chunks[c], __ATOMIC_ACQUIRE) != NULL) {
            continue;  /* already published by us or a peer */
        }
        void**           nc_handle  = (void**)nova_alloc(sizeof(void*) * NOVA_SCHED_CHUNK);
        NovaSchedStopCb* nc_stop_cb = (NovaSchedStopCb*)nova_alloc(sizeof(NovaSchedStopCb) * NOVA_SCHED_CHUNK);
        /* Plan 83-go-cmn Ф.2: parked_co directory replaces the deleted pending_wake. */
        mco_coro**       nc_pco     = (mco_coro**)nova_alloc(sizeof(mco_coro*) * NOVA_SCHED_CHUNK);
        if (!nc_handle || !nc_stop_cb || !nc_pco) {
            fprintf(stderr, "nova: nova_sched_grow_state: nova_alloc failed\n");
            abort();
        }
        for (int o = 0; o < NOVA_SCHED_CHUNK; o++) {
            nc_handle[o]  = NULL;
            nc_stop_cb[o] = NULL;
            nc_pco[o]     = NULL;
        }
        /* CAS-publish parked_co_chunks[c] first; that single index is the
         * "ownership token" for this chunk index. Whoever wins it publishes
         * its sibling chunks (handle/stop_cb) too. RELEASE on success
         * so the zero-inited elements are visible to an ACQUIRE reader. */
        void* expected_null = NULL;
        if (__atomic_compare_exchange_n(
                &st->parked_co_chunks[c], &expected_null, nc_pco,
                false, __ATOMIC_RELEASE, __ATOMIC_ACQUIRE)) {
            /* Won this chunk index: publish the 2 siblings (RELEASE). */
            __atomic_store_n(&st->pending_handle_chunks[c], nc_handle, __ATOMIC_RELEASE);
            __atomic_store_n(&st->pending_stop_cb_chunks[c], nc_stop_cb, __ATOMIC_RELEASE);
        }
        /* Lost the CAS (peer published first) OR sibling slots may already be
         * populated by the winner: in either case our freshly-allocated
         * chunks for this index are now redundant. They are plain nova_alloc
         * (collectable) blocks with no remaining references → GC reclaims them;
         * no explicit free needed (and nova_alloc has no matching free in this
         * GC'd runtime). We simply drop them and let the published chunk win. */
    }
    /* Publish capacity LAST (RELEASE) — pairs with the accessor's ACQUIRE +
     * the caller's slot<capacity guard. capacity = published chunk count<<SHIFT
     * can never exceed NOVA_SCHED_MAX_CHUNKS<<SHIFT by construction. */
    __atomic_store_n(&st->capacity, needed_chunks << NOVA_SCHED_CHUNK_SHIFT, __ATOMIC_RELEASE);
}

/* Lookup-or-create state for given scope. Production-grade Ф.7: lazy
 * heap-alloc + arrays sized под scope.capacity (которая растёт через
 * nova_scope_grow + nova_sched_grow_state в spawn_into). */
static inline NovaSchedState* nova_sched_get_state(NovaFiberQueue* scope) {
    if (!scope) return NULL;
    if (scope->sched_state) return scope->sched_state;
    NovaSchedState* st = (NovaSchedState*)nova_alloc(sizeof(NovaSchedState));
    if (!st) {
        fprintf(stderr, "nova: nova_sched_get_state: nova_alloc failed\n");
        abort();
    }
    /* Ф.1b: NovaSchedState is nova_alloc'd (zeroed per alloc.h contract), so
     * all chunk directories are already all-NULL, wait_lock == 0 and capacity==0. No
     * explicit field init needed beyond documenting the invariant. */
    scope->sched_state = st;
    /* Grow до текущего scope.capacity (обычно ≥ NOVA_SCOPE_INITIAL_CAP). */
    int target = scope->capacity > 0 ? scope->capacity : NOVA_SCOPE_INITIAL_CAP;
    nova_sched_grow_state(scope, target);
    return st;
}

/* Drop state for scope. Production: no-op — GC автоматически соберёт
 * state когда NovaFiberQueue станет unreachable (после supervised_run
 * exit'а). Оставлена как API surface для будущей M:N миграции, где
 * eager-drop может быть полезен. */
static inline void nova_sched_drop_state(NovaFiberQueue* scope) {
    /* GC handles это автоматически. Если scope живёт в stack-allocated
     * NovaFiberQueue (как в emit_c для supervised), sched_state живёт
     * на managed heap и GC соберёт когда scope-stack-frame uniwind'ит. */
    if (scope) scope->sched_state = NULL;
}

/* ─── Park / wake ─────────────────────────────────────────────── */

/* ─── Plan 83-go-cmn Ф.2: gopark / goready (Go-style by-co handshake) ── */


/* ─── Vela В2: gopark / goready (Go's runtime/proc.go handshake) ───────
 *
 * The fiber's status word (`_nova_park_state`, laid out in fibers.h above
 * NOVA_FIBER_STATE_IDLE) is the whole protocol. A waiter is woken by its
 * POINTER: the one wake is nova_goready(co), and what makes a wake legal
 * is the status of that fiber, read by the CAS itself -- never the slot the
 * fiber happened to park under, and never a record the fiber may have left
 * behind. Go's sudog is the node a fiber parks on, and readyWithTime takes
 * it out of the semaphore's queue and hands its `g` to goready; here the
 * node is the fiber's own descriptor, and a primitive that knows its
 * waiter holds the pointer itself (sleep: expected_co; the wait registry of
 * a scope: parked_co[slot], claimed under the scope's lock).
 *
 *   gopark   (the fiber): RUNNING -> PARKED; take the token. A token is a
 *            wake that came before the commit: back to RUNNING, unlock
 *            inline, no yield. Otherwise stash the unlock and yield.
 *   goready  (any thread): RUNNING or PARKED without a token -> leave the
 *            token. The fiber's own thread acts on it: the commit takes it
 *            and does not park, or -- if the fiber had already yielded --
 *            the resuming worker sees it at its recheck and dispatches the
 *            fiber itself, after the fiber's TLS is saved. DESC -> IDLE by
 *            CAS: the winner dispatches. Any other word: a no-op (the wake
 *            is already taken care of; wakes are idempotent).
 *
 * Why the waker does not dispatch a merely-PARKED fiber (the 221.1 park/wake
 * TSan sweep, TLS class; TSan-confirmed on nvchan_select_mn_stress /
 * nvchan_select_cancel): between mco_yield and the resuming worker's TLS
 * save the fiber is not ready to be run elsewhere -- a dispatch there raced
 * the save of its fail/interrupt/effect state, and could enqueue a coroutine
 * whose mco state was not SUSPENDED yet (the popping worker then dropped
 * it: a lost wake). DESC is published only after that save, with RELEASE,
 * and the waker's ACQUIRE pairs with it. */

/* The dispatch tail of a WON wake election: the fiber is IDLE (the word
 * already says so) and is in no queue. Consistency order:
 *   (1) take its node out of the wait registry (if it is still there)
 *   (2) dispatch_ready(co): under M:N, a push into a worker deque
 * The reader of the registry that treats a token as "alive, dispatch in
 * flight" (not "gone") is supervised_step's liveness gate. */
static inline void _nova_goready_dispatch(mco_coro* co, NovaSpawnCtxBase* base) {
    NovaFiberQueue* scope = base->_nova_fiber_scope;
    int slot = base->_nova_worker_slot;
    if (mco_status(co) == MCO_DEAD) return;
    /* Test door, point 6: the fixture's own wake plays the waker that
     * holds a foreign lock -- the dispatch is owed to its release. The
     * door is read and written by whatever threads wake fibers; two wakers
     * may both see it armed, so its fields are accessed atomically
     * (registry 221.1, the test door's scope word; a plain compare of the
     * scope against a plain store of it was a data race between two
     * wakers -- the process exit note and the driver's sleep close_cb). */
    if (__atomic_load_n(&_nova_test_park_door_state.armed, __ATOMIC_ACQUIRE) ==
            NOVA_TEST_PARK_DOOR_DEFER_WAKE &&
        (void*)co != __atomic_load_n(&_nova_test_park_door_state.scope, __ATOMIC_ACQUIRE)) {
        __atomic_store_n(&_nova_test_park_door_state.armed, 0, __ATOMIC_RELEASE);
        __atomic_store_n(&_nova_test_park_door_state.scope, (void*)co, __ATOMIC_RELEASE);
        __atomic_store_n(&_nova_test_park_door_state.observations,
                         NOVA_TEST_PARK_DOOR_OBS_DEFERRED, __ATOMIC_RELEASE);
        nova_fiber_state_cas(co, NOVA_FIBER_STATE_IDLE, NOVA_FIBER_STATE_READY_DEFERRED);
        return;
    }
    if (scope && slot >= 0) {
        NovaSchedState* st = nova_sched_find_state(scope);
        if (st && slot < nova_sched_cap_acq(st)) {
            mco_coro** cell = nova_sched_parked_co_at(st, slot);
            if (cell) {
                nova_sched_wait_lock(st);
                if (__atomic_load_n(cell, __ATOMIC_ACQUIRE) == co)
                    __atomic_store_n(cell, (mco_coro*)NULL, __ATOMIC_RELEASE);
                nova_sched_wait_unlock(st);
            }
        }
    }
    if (scope && scope->dispatch_ready) {
        scope->dispatch_ready(scope->dispatch_ctx, co);
    } else {
        /* Bootstrap (dispatch_ready==NULL, or no fiber scope at all — the
         * main fiber's ctx carries none): supervised_step sees fiber_state
         * IDLE and resumes the fiber itself — but only once its driver
         * steps again, and the driver may be blocked in
         * uv_run(UV_RUN_ONCE) on a loop this thread's wake never touches.
         * Poke it (221.1 №1406; runtime.c has the full account). */
        nova_runtime_poke_bootstrap_driver();
    }
}

/* The election of one wake: a CAS on the fiber's word. Returns true for the
 * winner that has to run the dispatch tail (DESC -> IDLE); false when the
 * wake is done without one (token left, or nothing to do). No allocation,
 * no queue: safe under any lock, from any thread / libuv callback. */
static inline nova_bool _nova_goready_elect(mco_coro* co, NovaSpawnCtxBase** base_out) {
    if (!co) return false;
    NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);
    if (!base) return false;  /* legacy fiber without a base: never gopark'd */
    *base_out = base;
    for (;;) {
        int32_t w = __atomic_load_n(&base->_nova_park_state, __ATOMIC_ACQUIRE);
        int32_t status = w & NOVA_FW_STATUS_MASK;
        if (status == NOVA_PARK_DESC) {
            int32_t cur = w;
            if (__atomic_compare_exchange_n(&base->_nova_park_state, &cur,
                                            (int32_t)NOVA_FIBER_STATE_IDLE, false,
                                            __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
                return true;
            }
            continue;  /* another waker, or the fiber moved on: re-read */
        }
        if (status == NOVA_FIBER_STATE_PARKED || status == NOVA_FIBER_STATE_RUNNING) {
            if (w & NOVA_FW_TOKEN) return false;  /* a wake is already pending */
            int32_t cur = w;
            if (__atomic_compare_exchange_n(&base->_nova_park_state, &cur,
                                            (int32_t)(w | NOVA_FW_TOKEN), false,
                                            __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
                return false;
            }
            continue;
        }
        return false;  /* IDLE (dispatched or never waiting) / DEAD: no-op */
    }
}

/* ─── Wake, then publish (Vela В2: the woken pointer must be alive) ────
 *
 * For the waker whose waiter leaves on a PUBLISHED FLAG as well as on a
 * wake -- the driver sleep: its park predicate is the CLOSED stage, so the
 * fiber may return from the wait and die without ever taking a dispatch.
 * With CLOSED published first, nova_goready then read a coroutine that
 * was already destroyed and whose memory the next spawn was zeroing
 * (registry 221.1, the driver sleep's close_cb). The pointer is the
 * addressee: it has to be alive for the whole wake, so the wake comes
 * FIRST and the publication LAST. That order holds for the DESC branch
 * below, where the fiber cannot run before its dispatch. It cannot hold
 * for a fiber that is not provably suspended: a token left on it would be
 * taken by its next park BEFORE the publication, and with the predicate
 * still false the park would return complete and the caller would park
 * again for a second wake that never comes (the waker is done).
 *
 * INVARIANT. The publication comes first and the token last, and the
 * token is left for EVERY status from which the fiber can still reach G1
 * of nova_gopark -- PARKED, RUNNING, IDLE, READY_DEFERRED. Publication
 * without a trace is right only where the fiber cannot reach a predicate
 * check without seeing the publication first: DESC (publish, then the
 * dispatch that alone lets it run) and DEAD. A waker that only publishes
 * on any other status can lose the wake: it read the word, and between
 * that read and its own publication the fiber passes its predicate check
 * and yields (registry 221.1 №2193; two statuses measured, RUNNING and
 * IDLE, the reproducer hung 2--5 of 40).
 *
 * The publication is made ONCE, before the word is read; the wake is then
 * chosen by the fiber's status. After the publication the waker touches
 * the fiber's word only, and moves it only where the fiber is provably
 * suspended or the token is left on it:
 *
 *   DESC    -> IDLE by CAS: the fiber is suspended and in no queue. It
 *              cannot run before its dispatch. The publication is already
 *              done: a fiber resumed on that IDLE finds its flag set. With
 *              the publication after the CAS it did not: the loop that
 *              resumes on IDLE ran the fiber before the publication, the
 *              fiber re-parked into DESC, and the dispatch was spent
 *              (registry 221.1, the same reproducer after the first fix;
 *              one hang measured with the wake recorded).
 *   PARKED  -> the token (the publication is done). The fiber is parked or
 *              committing to its park; it leaves only through the token
 *              or through the predicate, and both are a CAS on the word
 *              this CAS fails against if the fiber has just left.
 *   RUNNING -> the token, as for PARKED. The fiber is executing the
 *              prologue of its wait on its own thread. That prologue is,
 *              in nova_gopark: the word
 *              := PARKED (G0), then the token is taken (G1), then the
 *              predicate is read. A waker that only published here lost
 *              the wake: it read RUNNING before G0 and published after
 *              the predicate was read; the fiber yielded with PARKED and
 *              no token, the resume handshake turned that into DESC, and
 *              nobody was left to dispatch it.
 *   IDLE, READY_DEFERRED -> the token, as for PARKED. The fiber is
 *              suspended with a dispatch owed to it (it sits in a deque,
 *              or in the deferred-dispatch hold); it reaches G1 through
 *              that resume. The dispatch is not enough by itself, which
 *              is what this branch used to assume ("a dispatch is already
 *              owed"): the waker reads the word BEFORE publishing and may
 *              be delayed up to its publication; the fiber is resumed by
 *              the dispatch it already had, re-checks its predicate,
 *              finds it false and parks again -- into DESC, with no
 *              dispatch and no token left (measured: the waker read IDLE
 *              between another wake's DESC -> IDLE and the resume's
 *              IDLE -> RUNNING, and published after the fiber's second
 *              park).
 *   DEAD    -> nothing further: the wake is a no-op.
 *   ONE publication. It is made once, before the loop, and no turn of the
 *   loop repeats it. Each turn is the same election as _nova_goready_elect
 *   -- a CAS on the word, a re-read when the fiber moved on -- and differs
 *   from it only by the publication that precedes it. A publication
 *   repeated on a later turn reached a sleeper that had already left on
 *   the first one: the driver sleep keeps its state in the caller's stack
 *   frame, the next sleep reuses that frame, and the second CLOSED made
 *   its park return before its timer was armed (the same reproducer; a
 *   SIGSEGV in the driver's arm handler, the frame already someone else's).
 *   After the publication the waker touches the fiber's context word only;
 *   the frame behind publish_ctx it does not read again.
 *   Why a token left on any of these four statuses is not lost on the way
 *   to G1. Every move of the status bits keeps the token bit: G0 is
 *   nova_fiber_state_store, which CASes the STATUS bits only (fibers.h,
 *   `desired = (expected & ~NOVA_FW_STATUS_MASK) | state`), so PARKED
 *   arrives with the token still on it; the resume door is
 *   nova_fiber_state_cas(IDLE -> RUNNING) (fibers.h, nova_resume_fiber),
 *   built on the same masked `desired`, so a fiber woken while IDLE or
 *   READY_DEFERRED starts running with the token; G1 is
 *   nova_fiber_token_take, which clears exactly that bit and reports it;
 *   and the ready-before-park exit of nova_gopark CASes back to RUNNING
 *   keeping the token bit it reads. No code compares the whole word with
 *   a bare status: the one status comparison outside these helpers reads
 *   through NOVA_FW_STATUS_MASK (fibers.h, the `out.parked` of
 *   nova_resume_fiber); the exact-word CAS (nova_fiber_word_cas) is used
 *   only with the full word read a line before. With the publication
 *   before the token, a token that G1 takes always comes with the flag
 *   already published. A token left by a waker that is not this wait's
 *   (a second wake of an earlier sleep) costs the fiber one spurious
 *   return from its next park; every waiter re-checks after it:
 *   nova_sched_park_until (below, `spurious wake -> re-park`), and the
 *   three park_with_unlock_or_ready sites, which lock the primitive and
 *   read the waiter's outcome in a loop (sync_barrier.h, sync_condvar.h,
 *   sync_primitives.h nova_sync_wait_handoff).
 *
 * With that order every exit of the wait happens after the waker's last
 * access to the wait's own state: through the publication (release store,
 * acquire load), through the token, or through the dispatch. The sleeper
 * may leave as soon as the publication is visible -- and the waker, whose
 * publication is done, no longer follows it into its frame. */
static inline void nova_goready_publish(mco_coro* co,
                                         void (*publish)(void*), void* publish_ctx) {
    NovaSpawnCtxBase* base = co ? (NovaSpawnCtxBase*)mco_get_user_data(co) : NULL;
    if (!base) {
        /* A fiber without a base never parks through nova_gopark: the
         * publication alone is its whole wake. */
        publish(publish_ctx);
        return;
    }
    /* ONE publication, and it comes before the loop: nothing below touches
     * publish_ctx again. A failed CAS means the fiber moved on, and the
     * sleeper of a driver sleep moves on because of the publication -- it
     * leaves, and its next sleep reuses the same stack frame. A second
     * publication on the next turn wrote CLOSED into that new frame: its
     * park returned at once, and the driver then armed a frame its owner
     * had left (registry 221.1, the cancel-race reproducer on 0.1.15;
     * SIGSEGV in the arm handler). With the publication first and once,
     * it is the waker's last access to the frame. */
    publish(publish_ctx);
    for (;;) {
        int32_t w = __atomic_load_n(&base->_nova_park_state, __ATOMIC_ACQUIRE);
        int32_t status = w & NOVA_FW_STATUS_MASK;
        if (status == NOVA_PARK_DESC) {
            int32_t cur = w;
            if (__atomic_compare_exchange_n(&base->_nova_park_state, &cur,
                                            (int32_t)NOVA_FIBER_STATE_IDLE, false,
                                            __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
                _nova_goready_dispatch(co, base);
                return;
            }
            continue;  /* another waker, or the fiber moved on: re-read */
        }
        /* PARKED, RUNNING, IDLE, READY_DEFERRED: all of them can still
         * reach G1 of nova_gopark, so all of them take the token -- the
         * INVARIANT above. DESC was handled; DEAD takes nothing. The CAS
         * keeps the status bits and adds the token only. The publication
         * is already done: a CAS that fails here means the fiber moved
         * on, and the next turn reads its new status. */
        if (status != NOVA_PARK_DESC && status != NOVA_FIBER_STATE_DEAD
            && !(w & NOVA_FW_TOKEN)) {
            int32_t cur = w;
            if (__atomic_compare_exchange_n(&base->_nova_park_state, &cur,
                                            (int32_t)(w | NOVA_FW_TOKEN), false,
                                            __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
                return;
            }
            continue;  /* the fiber moved on: re-read */
        }
        return;
    }
}

/* ─── Deferred dispatch (Vela В2; Go's semaphore handoff) ─────────────
 *
 * For a waker that holds a LOCK OF ITS OWN -- the primitive's -- when it
 * wakes a waiter:
 *
 *     lock(my_mutex);
 *     ... take the waiter's node off the queue ...
 *     nova_goready_deferred(waiter);        // the wake is won HERE
 *     unlock(my_mutex);
 *     nova_goready_dispatch_pending(waiter); // the fiber is queued HERE
 *
 * nova_goready under a foreign lock dispatches from under it: the fiber
 * lands in a deque at once, another worker resumes it, and it turns back
 * on the mutex its waker has not released yet (Go does the same wake in
 * two: the sudog leaves the queue under the treap lock, readyWithTime
 * runs after the unlock). The deferred pair makes that impossible: the
 * election is the same CAS on the fiber's word, but a win parks the fiber
 * in READY_DEFERRED -- awake, in no queue, closed to the resume door --
 * and only the completion after the unlock runs the dispatch tail.
 *
 * The completion is the caller's, on the same thread, straight after its
 * unlock: between the two calls there is nothing that can fail. It is
 * idempotent and a no-op for a fiber that owes nothing. A fiber left in
 * READY_DEFERRED by a caller that skipped the completion is never
 * dispatched: the pair is one obligation. */
static inline void nova_goready_deferred(mco_coro* co) {
    NovaSpawnCtxBase* base = NULL;
    if (!_nova_goready_elect(co, &base)) return;
    /* Won: IDLE now. Hold the dispatch back until the completion. */
    nova_fiber_state_cas(co, NOVA_FIBER_STATE_IDLE, NOVA_FIBER_STATE_READY_DEFERRED);
}

/* The second half of nova_goready_deferred: after the waker's unlock. */
static inline void nova_goready_dispatch_pending(mco_coro* co) {
    if (!co) return;
    if (!nova_fiber_state_cas(co, NOVA_FIBER_STATE_READY_DEFERRED, NOVA_FIBER_STATE_IDLE)) return;
    NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);
    if (base) _nova_goready_dispatch(co, base);
}

/* nova_goready(co): THE wake, by pointer. Idempotent, safe from any thread.
 * `co` is the fiber that waits -- held by the primitive that owns the wait,
 * or taken from the scope's wait registry under its lock. Never re-derived
 * from scope->fibers[slot] (the slot may be NULL'd-but-alive or reused). */
static inline void nova_goready(mco_coro* co) {
    NovaSpawnCtxBase* base = NULL;
    if (_nova_goready_elect(co, &base)) _nova_goready_dispatch(co, base);
}

/* Point 8: only the process-exit callback calls this, after READY won.
 * The observation is published after the waiter is held in READY_DEFERRED.
 * An early callback that can only leave a wake token does not fire the door. */
static inline void nova_goready_test_process_exit(mco_coro* co) {
    NovaSpawnCtxBase* base = NULL;
    if (!_nova_goready_elect(co, &base)) return;
    int point = NOVA_TEST_PARK_DOOR_PROCESS_EXIT;
    if (__atomic_compare_exchange_n(&_nova_test_park_door_state.armed, &point,
            NOVA_TEST_PARK_DOOR_PROCESS_EXIT_CLAIMED, false,
            __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        nova_bool held = nova_fiber_state_cas(co, NOVA_FIBER_STATE_IDLE,
                                              NOVA_FIBER_STATE_READY_DEFERRED);
        if (held) {
            __atomic_store_n(&_nova_test_park_door_state.scope, (void*)co, __ATOMIC_RELEASE);
            __atomic_store_n(&_nova_test_park_door_state.observations,
                             NOVA_TEST_PARK_DOOR_OBS_DEFERRED, __ATOMIC_RELEASE);
        }
        __atomic_store_n(&_nova_test_park_door_state.armed, 0, __ATOMIC_RELEASE);
        if (held) return;
    }
    _nova_goready_dispatch(co, base);
}

/* ─── Test door (Vela W1, registry 221.1 park core) ──────────────────
 *
 * Three points, each without a runtime event a fixture could order its
 * steps by. The door is armed for one fiber's (scope, slot) and fires
 * once; `armed == 0` costs one acquire load. Fixtures only.
 *
 *  - BEFORE_WAIT (park_door_arm(1)): after the fiber published its slot,
 *    before the WAIT commit. The hook plays the cross-thread waker that
 *    arrives in that window and finds no token: it leaves its token on the
 *    parking fiber itself (a token, no dispatch) -- what the cancel
 *    fan-out's nova_scope_cancel_wake_all does to a fiber it no longer
 *    reaches. Then it HOLDS the parking fiber's thread (nanosleep loop,
 *    10 s at most) until the fixture calls park_door_release(): without
 *    the hold the other fiber's wake lands after the commit in practice,
 *    and the window is never reached. The hold blocks a worker thread,
 *    so a fixture may hold only a fiber whose partner runs elsewhere
 *    (the supervised body runs on the main thread).
 *  - BEFORE_MARK (park_door_arm(2)): after the caller's register_pending,
 *    before the node is registered. The hook records what the registry's
 *    cell of the slot
 *    holds there (OBS_STALE: another fiber) and plays the cancel that
 *    reaches the slot in that window (nova_sched_cancel_pending_slot, the
 *    per-slot body of the cancel fan-out).
 *  - PMUTEX_UNLOCK (park_door_arm(7)): the arming fiber's thread stops
 *    right before the write of its next park mutex release (sync.h,
 *    nova_park_mutex_unlock) until a contender has published that it
 *    sleeps on that word, plus 100 ms for it to reach the kernel. The
 *    late sleeper of a release: the one that appeared after the
 *    releaser's last read. The hook is _nova_test_park_mutex_unlock_door
 *    (runtime.c); `scope` names the arming fiber.
 *  - SLOT_FREED (park_door_arm(3)): no stop. The hook in
 *    nova_scope_free_slot reports that a fiber gave its slot back (any
 *    queue: the slot lives in the home worker's queue) -- the event after
 *    which the next fiber of that queue reuses the slot.
 *  - TOKEN_CANCEL (park_door_arm(5)): the calling fiber's next
 *    tok.cancel() stops after it claimed the cancellation and before it
 *    reads the token's scope, and holds the thread until the fixture
 *    calls park_door_release(), 2 s at most (the exit it waits for is
 *    serialized behind it on the fixed tree, so no fixture fiber can let
 *    it go there). There the fixture plays the exit of the scope the
 *    token is bound to (registry 221.1, the cancel racing the scope's
 *    exit). No fiber is readied: unlike point 1, the held fiber goes on
 *    by itself once let go. The report keeps the FIRED bit and adds
 *    OBS_HELD (16) for as long as the thread is held: what the owner of
 *    the scope reads when it leaves the block. */
#define NOVA_TEST_PARK_DOOR_OFF         0
#define NOVA_TEST_PARK_DOOR_BEFORE_WAIT 1
#define NOVA_TEST_PARK_DOOR_BEFORE_MARK 2
#define NOVA_TEST_PARK_DOOR_SLOT_FREED  3
#define NOVA_TEST_PARK_DOOR_OBS_FIRED   1  /* the hook ran */
#define NOVA_TEST_PARK_DOOR_OBS_STALE   2  /* parked_co[slot] named another fiber */
#define NOVA_TEST_PARK_DOOR_OBS_SLOT_FREED 4  /* a slot of the scope was freed */

static inline void nova_sched_cancel_pending_slot(NovaFiberQueue* scope, int slot);

static inline void _nova_test_park_door(int point, NovaFiberQueue* scope,
                                        int slot, mco_coro* co) {
    if (__atomic_load_n(&_nova_test_park_door_state.armed, __ATOMIC_ACQUIRE) != point) return;
    if (__atomic_load_n(&_nova_test_park_door_state.scope, __ATOMIC_ACQUIRE) != (void*)scope ||
        __atomic_load_n(&_nova_test_park_door_state.slot, __ATOMIC_ACQUIRE) != slot) return;
    int obs = NOVA_TEST_PARK_DOOR_OBS_FIRED;
    if (point == NOVA_TEST_PARK_DOOR_BEFORE_WAIT ||
        point == NOVA_TEST_PARK_DOOR_TOKEN_CANCEL) {
        int releases = __atomic_load_n(&_nova_test_park_door_state.releases, __ATOMIC_ACQUIRE);
        /* The hold: at most 1 s (0.5 s), NOVA_TEST_DOOR_TICKS (sync.h). */
        int64_t waits = NOVA_TEST_DOOR_TICKS(point == NOVA_TEST_PARK_DOOR_TOKEN_CANCEL
                                             ? 1000 * 1000 * 1000LL : 500 * 1000 * 1000LL);
        __atomic_store_n(&_nova_test_park_door_state.held, 1, __ATOMIC_RELEASE);
        if (point == NOVA_TEST_PARK_DOOR_BEFORE_WAIT) {
            nova_goready(co);
        } else {
            obs |= NOVA_TEST_PARK_DOOR_OBS_HELD;
        }
        __atomic_store_n(&_nova_test_park_door_state.armed, 0, __ATOMIC_RELEASE);
        __atomic_store_n(&_nova_test_park_door_state.observations, obs, __ATOMIC_RELEASE);
        for (int64_t waited = 0; waited < waits; waited++) {
            if (__atomic_load_n(&_nova_test_park_door_state.releases, __ATOMIC_ACQUIRE) != releases) break;
            _nova_os_thread_sleep_ns(NOVA_TEST_DOOR_TICK_NS);
        }
        if (point == NOVA_TEST_PARK_DOOR_TOKEN_CANCEL) obs = NOVA_TEST_PARK_DOOR_OBS_FIRED;
        __atomic_store_n(&_nova_test_park_door_state.held, 0, __ATOMIC_RELEASE);
        __atomic_store_n(&_nova_test_park_door_state.observations, obs, __ATOMIC_RELEASE);
        return;
    }
    __atomic_store_n(&_nova_test_park_door_state.armed, 0, __ATOMIC_RELEASE);
    if (point == NOVA_TEST_PARK_DOOR_BEFORE_MARK) {
        NovaSchedState* st = nova_sched_find_state(scope);
        if (st && slot < nova_sched_cap_acq(st)) {
            mco_coro** pco = nova_sched_parked_co_at(st, slot);
            mco_coro* held_co = pco ? __atomic_load_n(pco, __ATOMIC_ACQUIRE) : NULL;
            if (held_co && held_co != co) obs |= NOVA_TEST_PARK_DOOR_OBS_STALE;
        }
        nova_sched_cancel_pending_slot(scope, slot);
    }
    __atomic_store_n(&_nova_test_park_door_state.observations, obs, __ATOMIC_RELEASE);
}

/* Deadline fire of fiber_park_until (_nova_fiber_park_dl_cb), any fiber's
 * timer: the event a fixture waits on to learn that a timer is still
 * armed. One-shot like the other points; adds its bit. */
#define NOVA_TEST_PARK_DOOR_DEADLINE_FIRE 4
#define NOVA_TEST_PARK_DOOR_OBS_DEADLINE_FIRE 8

static inline void _nova_test_park_door_deadline_fire(void) {
    if (__atomic_load_n(&_nova_test_park_door_state.armed, __ATOMIC_ACQUIRE) !=
        NOVA_TEST_PARK_DOOR_DEADLINE_FIRE) return;
    __atomic_store_n(&_nova_test_park_door_state.armed, 0, __ATOMIC_RELEASE);
    __atomic_fetch_add(&_nova_test_park_door_state.observations,
                       NOVA_TEST_PARK_DOOR_OBS_FIRED | NOVA_TEST_PARK_DOOR_OBS_DEADLINE_FIRE,
                       __ATOMIC_ACQ_REL);
}

/* Arm the door for the calling fiber's next park at `point` (3: for the
 * next slot of any queue that is given back). */
static inline nova_unit nova_fn_park_door_arm(nova_int point) {
    if (point == NOVA_TEST_PARK_DOOR_PROCESS_EXIT) {
        __atomic_store_n(&_nova_test_park_door_state.observations, 0, __ATOMIC_RELEASE);
        __atomic_store_n(&_nova_test_park_door_state.armed, (int)point, __ATOMIC_RELEASE);
        return NOVA_UNIT;
    }
    _nova_test_park_door_state.scope = (void*)_nova_active_scope;
    _nova_test_park_door_state.slot  = _nova_active_slot;
    /* Point 6 names the ARMING fiber in `scope`: its own dispatches (a
     * sleep of the waker under its lock) pass the door untouched. */
    if (point == NOVA_TEST_PARK_DOOR_DEFER_WAKE ||
        point == NOVA_TEST_PARK_DOOR_PMUTEX_UNLOCK)
        _nova_test_park_door_state.scope = (void*)mco_running();
    /* Point 3 adds its bit to what is already there: a fixture arms it
     * while the report of point 1 is still waiting for its reader. */
    if (point != NOVA_TEST_PARK_DOOR_SLOT_FREED && point != NOVA_TEST_PARK_DOOR_DEADLINE_FIRE)
        _nova_test_park_door_state.observations = 0;
    __atomic_store_n(&_nova_test_park_door_state.armed, (int)point, __ATOMIC_RELEASE);
    return NOVA_UNIT;
}

/* The NOVA_TEST_PARK_DOOR_OBS_* bits of the fire, and zero them. */
static inline nova_int nova_fn_park_door_take(void) {
    return __atomic_exchange_n(&_nova_test_park_door_state.observations, 0, __ATOMIC_ACQ_REL);
}

/* The observations without clearing them: for the fixture's own wait on
 * the door's report, which must not take the report away from a predicate
 * that reads it. */
static inline nova_int nova_fn_park_door_peek(void) {
    return __atomic_load_n(&_nova_test_park_door_state.observations, __ATOMIC_ACQUIRE);
}

/* Let go of the fiber the door holds at point 1. At point 6 it is the
 * waker's exit from under its lock: the dispatch the door held back. */
static inline nova_unit nova_fn_park_door_release(void) {
    /* Point 8 may still be armed on a fixture timeout. Either disarm it,
     * or wait for the in-flight callback to publish its held dispatch. */
    int point = NOVA_TEST_PARK_DOOR_PROCESS_EXIT;
    (void)__atomic_compare_exchange_n(&_nova_test_park_door_state.armed, &point,
                                      0, false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE);
    for (int64_t waited = 0;
         __atomic_load_n(&_nova_test_park_door_state.armed, __ATOMIC_ACQUIRE) ==
             NOVA_TEST_PARK_DOOR_PROCESS_EXIT_CLAIMED;
         waited++) {
        if (waited >= NOVA_TEST_DOOR_TICKS(1000 * 1000 * 1000LL)) {
            /* The callback still owns the dispatch. Fail the fixture instead
             * of returning without an owner or releasing an unpublished slot. */
            fprintf(stderr, "nova: test park door 8 timed out claiming the process exit dispatch\n");
            abort();
        }
        _nova_os_thread_sleep_ns(NOVA_TEST_DOOR_TICK_NS);
    }
    __atomic_fetch_add(&_nova_test_park_door_state.releases, 1, __ATOMIC_ACQ_REL);
    if (__atomic_exchange_n(&_nova_test_park_door_state.observations, 0, __ATOMIC_ACQ_REL) &
        NOVA_TEST_PARK_DOOR_OBS_DEFERRED) {
        nova_goready_dispatch_pending((mco_coro*)__atomic_load_n(
            &_nova_test_park_door_state.scope, __ATOMIC_ACQUIRE));
    }
    return NOVA_UNIT;
}

typedef nova_bool (*NovaParkPredicate)(void* ctx);

/* Commit the current fiber to a wait. A predicate-backed wait may finish
 * inline if its operation is complete and no waker has taken dispatch; a
 * bare one comes back inline when a waker latched READY before the commit.
 * For lock-backed waits the scheduler releases unlock_fn after yield (the
 * inline returns release it themselves). */
static inline void nova_gopark(void (*unlock_fn)(void*), void* unlock_arg,
                               NovaParkPredicate pred, void* pred_ctx) {
    mco_coro* co = mco_running();
    if (!co) {
        fprintf(stderr, "nova: nova_gopark: not in fiber context\n");
        abort();
    }
    /* G0: RUNNING -> PARKED. The fiber's own move: from here a waker sees a
     * fiber that is entering its wait and knows to leave a token. */
    nova_fiber_state_store(co, NOVA_FIBER_STATE_PARKED);
    _nova_test_park_door(NOVA_TEST_PARK_DOOR_BEFORE_WAIT, _nova_active_scope,
                         _nova_active_slot, co);
    /* G1, the commit: take the token. */
    nova_bool complete = nova_fiber_token_take(co);
    if (!complete && pred && pred(pred_ctx)) complete = true;
    if (complete) {
        /* Ready before park: a waker reached this fiber before it yielded,
         * or its own operation is done. No yield, no dispatch: the fiber
         * was never descheduled. A token that a waker adds right now rides
         * along into RUNNING and is the next park's spurious return (a bare
         * park is always re-checked after -- channels.h loops under its
         * lock; that is the documented contract). The lock is released here,
         * by the fiber that took it, exactly as the scheduler would after a
         * yield. */
        for (;;) {
            int32_t w = nova_fiber_word_load(co);
            if (nova_fiber_word_cas(co, w,
                                    (int32_t)((w & NOVA_FW_TOKEN) | NOVA_FIBER_STATE_RUNNING),
                                    __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
                break;
            }
        }
        if (unlock_fn) unlock_fn(unlock_arg);
        return;
    }
    _nova_park_unlock_fn  = unlock_fn;
    _nova_park_unlock_arg = unlock_arg;
    /* Plan 201 Ф.2: this IS the scheduling point (control leaves this fiber
     * here) — tripwire for the "ambient TLS staging slot with no-scheduling-
     * window invariant" defect class (see effects.h doc-comment above
     * nova_assert_no_ambient_error_staging). Debug-only, no-op in release. */
    NOVA_ASSERT_NO_AMBIENT_ERROR_STAGING();
    mco_yield(co);
    /* Resumed: the scheduler already drained the unlock (yield path), and
     * the resumer's door (IDLE -> RUNNING) has put the word back to
     * RUNNING. Nothing is left over from the wait on the fiber.
     *
     * The pair is NOT cleared here (Vela В3; registry 1988, the class of
     * the park-unlock TLS slot). It was stashed on the thread the fiber
     * parked on, and that same thread drained it -- read, cleared, called
     * -- in nova_resume_fiber, right after mco_yield returned to it and
     * before any dispatch of this fiber. A clear here runs on whichever
     * thread resumes the fiber, which may be another one: it writes that
     * thread's pair, which is already empty. So the store was never
     * needed, and it was the one access to the pair from a thread other
     * than the one that owns it: an address of this pair held across the
     * yield (the optimizer is free to keep one in a register) would have
     * cleared the parking thread's slot instead -- a lost deferred
     * unlock. Without it the pair is touched by its own thread only. */
}

/* ─── The wait registry: park under (scope, slot), wake by pointer ────
 *
 * These keep the (scope, slot) park surface the primitives use (channels,
 * sync, sleep, select, net.c, driver, cancel). The slot is where the
 * parking fiber puts its node; it is not how anybody is woken. A fiber
 * joins the registry of its scope when it parks and leaves it when its
 * wait returns; a wake that has only the slot (the cancel walk, the legacy
 * door) claims the node under the registry lock and wakes the pointer. */

/* Publish the parking fiber's node: parked_co[slot] = co. Runs BEFORE the
 * gopark commit, so a wake that comes through the slot in the window
 * between this and the commit finds the fiber and leaves it a token. The
 * node is taken back on every exit of the wait (_nova_park_leave), by the
 * same fiber: the cell then names nobody. */
static inline void _nova_park_join(NovaFiberQueue* scope, int slot, mco_coro* co) {
    NovaSchedState* st = nova_sched_get_state(scope);
    if (slot < nova_sched_cap_acq(st)) {
        mco_coro** cell = nova_sched_parked_co_at(st, slot);
        if (cell) {
            nova_sched_wait_lock(st);
            __atomic_store_n(cell, co, __ATOMIC_RELEASE);
            nova_sched_wait_unlock(st);
        }
    }
}

/* Take the node back -- only if it is still this fiber's: a wake may have
 * claimed it already, and after a slot's reuse it may be a later fiber's. */
static inline void _nova_park_leave(NovaFiberQueue* scope, int slot, mco_coro* co) {
    NovaSchedState* st = nova_sched_find_state(scope);
    if (st && slot < nova_sched_cap_acq(st)) {
        mco_coro** cell = nova_sched_parked_co_at(st, slot);
        if (cell) {
            nova_sched_wait_lock(st);
            if (__atomic_load_n(cell, __ATOMIC_ACQUIRE) == co)
                __atomic_store_n(cell, (mco_coro*)NULL, __ATOMIC_RELEASE);
            nova_sched_wait_unlock(st);
        }
    }
}

static inline void _nova_park_check_pair(NovaFiberQueue* scope, int slot, const char* who) {
    if (scope && slot >= 0 && slot < __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE)) return;
    /* Plan 221.1 №162: name the SITUATION, not just the failed bounds
     * check. The overwhelmingly common cause (closed by
     * nova_scope_alloc_body_self_slot for `supervised{}`/main-body
     * bodies) is a blocking operation running in a scope that never
     * reserved a slot for the fiber currently attempting to park in
     * it — either a scope with no children AND no self-registration
     * (a runtime/codegen bug: every `supervised{}` body and the
     * main-body fiber must self-register, see
     * nova_scope_alloc_body_self_slot in fibers.h), or a stale
     * (scope,slot) pair carried over from a DIFFERENT scope (e.g.
     * `_nova_active_slot` not saved/restored symmetrically around a
     * nested scope). */
    fprintf(stderr,
        "nova: %s: blocking operation attempted with no reserved fiber-slot "
        "in this scope (scope=%p count=%d slot=%d) -- a scope only has "
        "slots for its self-registered body (nova_scope_alloc_body_self_slot) "
        "and for spawn'd children; this pair is neither, which means the "
        "TLS (_nova_active_scope,_nova_active_slot) is stale for the "
        "scope actually being blocked in. See Plan 221.1 #162 / "
        "spec/decisions/06-concurrency.md.\n",
        who, (void*)scope, scope ? __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE) : -1, slot);
    abort();
}

static inline void _nova_park_not_fiber(const char* who) {
    fprintf(stderr, "nova: %s: not in fiber context\n", who);
    abort();
}

static inline void _nova_park_leave_checked(NovaFiberQueue* scope, int slot) {
    _nova_park_leave(scope, slot, mco_running());
}

/* Park current fiber under (scope, slot). Returns when a wake reaches it:
 * nova_goready on its pointer, a claim of its node in the registry, or a
 * spurious one. Не вызывать из не-fiber кода. */
static inline void nova_sched_park(NovaFiberQueue* scope, int slot) {
    _nova_park_check_pair(scope, slot, "nova_sched_park");
    mco_coro* co = mco_running();
    if (!co) _nova_park_not_fiber("nova_sched_park");
    _nova_test_park_door(NOVA_TEST_PARK_DOOR_BEFORE_MARK, scope, slot, co);
    _nova_park_join(scope, slot, co);
    nova_gopark(NULL, NULL, NULL, NULL);
    _nova_park_leave(scope, slot, co);
}

/* Plan 44.1 R2 C6: park_with_unlock — atomically transition to parked state
 * and release a lock, so wake from another thread cannot race with park.
 *
 * Pattern (lost-wakeup-free):
 *   nova_mutex_lock(&st->mu);
 *   // register waiter under lock
 *   nova_sched_park_with_unlock(scope, slot, _unlock_mu, &st->mu);
 *   // mutex is already released by the time we return
 *   nova_mutex_lock(&st->mu);
 *   // re-check state, unlink waiter
 *
 * Bootstrap implementation (single-thread): unlock BEFORE park is safe
 * because no other thread exists. Under Plan 23 M:N this MUST become
 * atomic — scheduler must transition fiber to parked state, then call
 * unlock_fn, then deschedule. Until then this API contract is the
 * single source of truth for callers; callers MUST use this instead of
 * lock+unlock+park because they will break under M:N otherwise.
 *
 * IMPORTANT: callers MUST re-check application state after park returns
 * (spurious wakes are allowed). For Plan 44.1 channels/select, the state
 * is `BaseWaiter.fired` atomic — if 0 after park, retry try_immediate
 * or park again. This re-check is correctness, not optimization. */
static inline void nova_sched_park_with_unlock_or_ready(NovaFiberQueue* scope, int slot,
                                                         void (*unlock_fn)(void*),
                                                         void* unlock_arg,
                                                         NovaParkPredicate ready,
                                                         void* ready_ctx) {
    _nova_park_check_pair(scope, slot, "nova_sched_park_with_unlock");
    mco_coro* co = mco_running();
    if (!co) _nova_park_not_fiber("nova_sched_park_with_unlock");
    /* Join the registry WHILE the resource lock is still held by the caller
     * (gopark releases it only post-yield). A racing waker thus finds the
     * node before it can reach us via the unlocked resource. */
    _nova_test_park_door(NOVA_TEST_PARK_DOOR_BEFORE_MARK, scope, slot, co);
    _nova_park_join(scope, slot, co);
    nova_gopark(unlock_fn, unlock_arg, ready, ready_ctx);
    _nova_park_leave(scope, slot, co);
}

static inline void nova_sched_park_with_unlock(NovaFiberQueue* scope, int slot,
                                                 void (*unlock_fn)(void*),
                                                 void* unlock_arg) {
    nova_sched_park_with_unlock_or_ready(scope, slot, unlock_fn, unlock_arg, NULL, NULL);
}

/* Claim the waiter node registered at (scope, slot) and wake that fiber by
 * its pointer. The one way to wake through a slot.
 *
 * The claim and the wake's ELECTION are one critical section of the
 * registry lock, and that is the whole point (registry 221.1, the stale
 * cell: fiber_stale_cell_carrier; the CountLatch class c03a38c85). A fiber
 * takes its node back under the same lock before its wait returns, so
 * while this lock is held the pointer in the cell names a fiber that is
 * still inside its park: it cannot have left, run on and died. A pointer
 * read here is therefore always a live waiter -- a wake can never land on
 * a record the woken fiber has already released, nor on the next occupant
 * of a reused slot. The cell is emptied here, so a second wake through the
 * slot finds nothing and does nothing. The dispatch tail (a push into a
 * deque) runs after the unlock: the fiber is IDLE and in no queue until
 * then, so it cannot move under the tail.
 *
 * What the slot cannot promise is WHO parked there last: a wake through a
 * slot reaches the fiber registered there now. A primitive that owns a
 * waiter holds its pointer and calls nova_goready itself. */
static inline void nova_sched_wake_registered(NovaFiberQueue* scope, int slot) {
    if (!scope || slot < 0 || slot >= __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE)) return;
    NovaSchedState* st = nova_sched_find_state(scope);
    if (!st || slot >= nova_sched_cap_acq(st)) return;
    mco_coro** cell = nova_sched_parked_co_at(st, slot);
    if (!cell) return;
    mco_coro* co = NULL;
    nova_bool won = false;
    NovaSpawnCtxBase* base = NULL;
    nova_sched_wait_lock(st);
    co = __atomic_load_n(cell, __ATOMIC_ACQUIRE);
    if (co) {
        __atomic_store_n(cell, (mco_coro*)NULL, __ATOMIC_RELEASE);
        won = _nova_goready_elect(co, &base);
    }
    nova_sched_wait_unlock(st);
    if (won) _nova_goready_dispatch(co, base);
}

/* The LEGACY by-slot door. It stays only for the call sites that still
 * name a wake by (scope, slot) -- the primitives' own migration to waking
 * by pointer is theirs, and the ratchet `wake_by_slot` counts their sites.
 * It does what nova_sched_wake_registered does and nothing more; when the
 * last by-slot site is gone, this wrapper goes with it. */
static inline void nova_sched_wake(NovaFiberQueue* scope, int slot) {
    nova_sched_wake_registered(scope, slot);
}

/* True если fiber в slot сейчас parked. */
static inline nova_bool nova_sched_is_parked(NovaFiberQueue* scope, int slot) {
    if (!scope || slot < 0 || slot >= __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE)) return false;
    NovaSchedState* st = nova_sched_find_state(scope);
    return st && slot < nova_sched_cap_acq(st) && nova_sched_parked_load(st, slot);
}

/* ─── Plan 83.4.1 (2026-05-23): park-with-predicate ──────────────
 *
 * Industry-standard pattern для spurious-wake-resilient park:
 * POSIX `pthread_cond_wait(cv, mu)` + caller-loop,
 * C++ `std::condition_variable::wait(lock, pred)`,
 * Go runtime `gopark(unlockf, ...)`,
 * tokio `Notify` + `Notified::poll`.
 *
 * Контракт: park возвращается **только** когда `pred(ctx)` вернёт `true`.
 * Spurious wake (включая M:N drain-quiescence-wake до завершения
 * close_cb для D93-async-handle'ов) автоматически re-park'ится в loop'е.
 *
 * Memory ordering: предикат-функция ОБЯЗАНА читать опубликованное
 * состояние с ACQUIRE-ordering (через `nova_aint_load(...,ACQUIRE)` и
 * аналоги), а wake-сайт ОБЯЗАН опубликовать «predicate-affecting»
 * состояние с RELEASE-ordering ДО пробуждения (захват узла в реестре). Park-instance
 * (`nova_sched_park`) делает `mco_yield`, который flush'ит регистры
 * и работает как compiler-barrier.
 *
 * Fast-path: если `pred` уже вернул `true` при входе, park не делается.
 *
 * Если `pred == NULL` — legacy single-shot park (равно `nova_sched_park`).
 * Это для backward-compat сайтов, где caller сам делает predicate-recheck. */

static inline void nova_sched_park_until(NovaFiberQueue* scope, int slot,
                                          NovaParkPredicate pred, void* ctx) {
    if (pred && pred(ctx)) return;       /* fast-path: condition уже выполнено */
    _nova_park_check_pair(scope, slot, "nova_sched_park_until");
    for (;;) {
        /* №656: futex/AtomicWaker — ПУБЛИКАЦИЯ НОСИТЕЛЯ ПЕРЕД ПЕРЕПРОВЕРКОЙ.
         * Прежний порядок (pred → park, без перепроверки между mark_slot и
         * WAIT) терял пробуждение, чей паблишер стреляет в окне между чтением
         * предиката и публикацией parked_co: паблишер без собственного wake
         * (close_cb sub-case B, driver.c) публиковал CLOSED, резолвить ему
         * было нечего, а файбер уходил в WAIT навсегда — 62-секундные
         * зависания presume_446_stress, застрявший назван поимённо (c330,
         * PARKED/WAIT, воркер-слот 72; реестр №656, серии 3-5). Сайт сна
         * (fibers.h Ф.3) ИМЕННО ЭТОТ протокол когда-то и документировал;
         * переход на generic park_until оправдывался «pending_wake[]
         * integration», удалённой shim-переписыванием, — обоснование молча
         * стало ложным (№645-класс в C-комментарии).
         *
         * Порядок Деккера: join публикует узел ожидания под замком реестра
         * (публикация до перепроверки) → перепроверка предиката читает
         * опубликованное паблишером (его сторона: store состояния → захват
         * узла под тем же замком). Хотя бы одна из сторон видит другую;
         * потерять пробуждение стало некому. Если предикат истинен после
         * публикации — узел снимается и возврат БЕЗ gopark: до коммита
         * никакой goready не мог оставить нам токен иначе как для
         * немедленного возврата, максимум — токен, который следующая
         * парковка с предикатом поглотит как spurious. */
        mco_coro* _co656 = mco_running();
        if (!_co656) _nova_park_not_fiber("nova_sched_park_until");
        _nova_test_park_door(NOVA_TEST_PARK_DOOR_BEFORE_MARK, scope, slot, _co656);
        /* The node goes into the registry under the registry lock; the
         * publisher's side of the Dekker pair below reads it under the
         * same lock (nova_sched_wake_registered), so one of the two sides
         * always sees the other. */
        _nova_park_join(scope, slot, _co656);
        if (pred(ctx)) {
            _nova_park_leave(scope, slot, _co656);
            return;
        }
        nova_gopark(NULL, NULL, pred, ctx);
        _nova_park_leave(scope, slot, _co656);
        if (pred(ctx)) return;           /* predicate satisfied */
        /* spurious wake → re-park */
    }
}

/* №656 (б): wake by pointer WITH A PROOF OF IDENTITY. For the publisher
 * that KNOWS its addressee (the driver's close_cb holds st->expected_co)
 * and must not wake what the slot's cell names: after a reuse the cell can
 * carry the pointer of ANOTHER fiber. The proof is the registry itself --
 * the waiter's node, read under the registry lock, equals the expected
 * pointer: the fiber published its wait and is alive inside it (for the
 * driver sleep the addressee is provably alive: the fiber does not leave
 * its sleep before CLOSED, and there is one close_cb per st). A mismatch or
 * an empty cell is a harmless no-op: the addressee has not published yet,
 * and its own post-join re-check of the predicate will see the state. The
 * wake is nova_goready on the pointer, never on the cell. */
static inline void nova_sched_wake_expected(NovaFiberQueue* scope, int slot,
                                             mco_coro* expected) {
    if (!scope || !expected || slot < 0 || slot >= __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE)) return;
    NovaSchedState* st = nova_sched_find_state(scope);
    if (!st || slot >= nova_sched_cap_acq(st)) return;
    mco_coro** cell = nova_sched_parked_co_at(st, slot);
    if (!cell) return;
    int same = 0;
    nova_sched_wait_lock(st);
    same = (__atomic_load_n(cell, __ATOMIC_ACQUIRE) == expected);
    nova_sched_wait_unlock(st);
    if (same) nova_goready(expected);
}

/* ─── Cancel-integration ──────────────────────────────────────── */

/* ─── [221.1 #2050] pre-cancel latch: a cancel that arrives BEFORE the wait ──
 *
 * The D93 contract above (register → park → wake) has a hole on its first
 * step. `supervised(cancel: tok)` delivers its cancel to a DIRECT body op
 * through the OWNER coroutine's real (scope, slot) — the one the op parks
 * under, D439 — by invoking whatever stop_cb is registered there. Delivered
 * while the slot is idle, it interrupts nothing and leaves nothing behind:
 * `tok.cancel()` before the block, or between two of its waits, and the next
 * `Time.sleep(3000)` slept all 3000 ms (measured, Oracle 0.1.9 and Carina).
 * The request was delivered before the wait registered, and the wake was
 * lost.
 *
 * The latch closes the hole on the registration step, which is where the
 * loss happens: a delivery to an idle slot is COUNTED on the owner scope,
 * and a wait registering on that slot afterwards interrupts itself exactly
 * as a cancel landing right after its registration would — its own stop_cb,
 * its own wake path, its own result. Nothing new is invented per op: the
 * latch only moves the D93 stop_cb call from "too early to hit anything"
 * to "the first moment there is something to hit".
 *
 * Lost-wake-free by the lock, not by timing. The owner scope's
 * `pre_cancel_lock` orders the two sides of every race:
 *   registration: publish stop_cb (SEQ_CST) → lock → read count → unlock
 *   delivery:     lock → count++ → unlock → read stop_cb → stop_cb(...)
 * If the registration read 0, its critical section preceded the delivery's,
 * so its stop_cb publish is visible to the delivery's read: the delivery
 * interrupts it. If the delivery's increment landed first, the registration
 * reads it and interrupts itself. One of the two always fires; both firing
 * is fine — every stop_cb is CAS-guarded against a second call.
 *
 * The count is per slot and NOT consumed by a registration: a cancelled
 * block stays cancelled, so every direct wait of its body is interrupted,
 * not only the first. Nested blocks of one coroutine each add one; a block
 * takes its own deliveries back on exit (nova_scope_release_pre_cancel),
 * and the slot's waits block normally again once the last of them left.
 *
 * Scope: waits that register through this header (sleep, net, fs, process,
 * channel waiters) and the driver-armed sleep, which consults the latch at
 * its entry (fibers.h). Bare parks without a stop_cb (sync primitives) and
 * spawned children are outside it — the children are reached by the scope's
 * own `cancel_requested`, which is what their yield check reads. */

static inline void nova_sched_pre_cancel_lock(NovaFiberQueue* owner) {
    int32_t expect = 0;
    while (!nova_aint_cas(&owner->pre_cancel_lock, &expect, 1)) {
        expect = 0;
    }
}

static inline void nova_sched_pre_cancel_unlock(NovaFiberQueue* owner) {
    __atomic_store_n(&owner->pre_cancel_lock, 0, __ATOMIC_RELEASE);
}

/* The owner scope's latch, as one critical section: `fn` runs with the
 * latch and — for a scope `q` — that scope's own closed mark and delivery
 * counter consistent. Nothing of the latch is read or written outside it
 * (not even the `pre_cancels` pointer: it is published by a plain store
 * in here). stop_cbs are NOT run inside: the lock is a spinlock, and a
 * foreign callback under it would be a lock-order hazard for nothing. */
static inline void nova_sched_pre_cancel_locked(NovaFiberQueue* owner,
                                                 NovaFiberQueue* q,
                                                 void (*fn)(NovaFiberQueue* owner,
                                                            NovaFiberQueue* q,
                                                            void* arg),
                                                 void* arg) {
    nova_sched_pre_cancel_lock(owner);
    fn(owner, q, arg);
    nova_sched_pre_cancel_unlock(owner);
}

static inline NovaPreCancel* nova_sched_pre_cancel_record(NovaFiberQueue* owner, int slot) {
    for (int i = 0; i < owner->pre_cancel_count; i++) {
        if (owner->pre_cancels[i].slot == slot) return &owner->pre_cancels[i];
    }
    return NULL;
}

/* The slot's record, created on first use. Caller holds the owner's lock. */
static inline NovaPreCancel* nova_sched_pre_cancel_ensure(NovaFiberQueue* owner, int slot) {
    NovaPreCancel* rec = nova_sched_pre_cancel_record(owner, slot);
    if (rec) return rec;
    if (owner->pre_cancel_count >= owner->pre_cancel_cap) {
        int new_cap = owner->pre_cancel_cap > 0 ? owner->pre_cancel_cap * 2 : 4;
        /* GC-managed: the records die with the owner scope. */
        NovaPreCancel* grown =
            (NovaPreCancel*)nova_alloc(sizeof(NovaPreCancel) * (size_t)new_cap);
        for (int i = 0; i < owner->pre_cancel_count; i++) {
            grown[i] = owner->pre_cancels[i];
        }
        owner->pre_cancels = grown;
        owner->pre_cancel_cap = new_cap;
    }
    rec = &owner->pre_cancels[owner->pre_cancel_count++];
    rec->slot  = slot;
    rec->count = 0;
    rec->dl    = 0;
    return rec;
}

static inline void nova_scope_arm_pre_cancel_locked(NovaFiberQueue* owner,
                                                    NovaFiberQueue* q,
                                                    void* unused) {
    (void)unused;
    const int slot = q->owner_slot;
    /* A closed scope takes no more deliveries: its exit already took
     * everything back, and a count added now would have no owner left to
     * release it — every later wait on that slot would be interrupted. */
    if (nova_abool_load(&q->pre_cancel_closed)) return;
    NovaPreCancel* rec = nova_sched_pre_cancel_ensure(owner, slot);
    rec->count++;
    /* Same critical section as the count: release claims exactly what was
     * counted, or — if it ran first — the closed mark above turns this
     * whole call into a no-op. There is no state in between. */
    nova_aint_store(&q->pre_cancel_deliveries,
                    nova_aint_load(&q->pre_cancel_deliveries) + 1);
}

/* Count one delivery of `q`'s cancel on q's owner slot. No-op for a scope
 * without an owner identity (slot < 0 — not expected in user code, D92).
 * Called from nova_scope_deliver_cancel and the pre-cancelled bind, BEFORE
 * the slot's stop_cb read. */
static inline void nova_scope_arm_pre_cancel(NovaFiberQueue* q) {
    if (!q || !q->owner_scope || q->owner_slot < 0) return;
    nova_sched_pre_cancel_locked(q->owner_scope, q, nova_scope_arm_pre_cancel_locked, NULL);
}

static inline void nova_scope_release_pre_cancel_locked(NovaFiberQueue* owner,
                                                        NovaFiberQueue* q,
                                                        void* arg) {
    const int32_t claimed = nova_aint_load(&q->pre_cancel_deliveries);
    NovaPreCancel* rec = nova_sched_pre_cancel_record(owner, q->owner_slot);
    if (rec) {
        rec->count -= claimed;
        if (rec->count < 0) rec->count = 0;
    }
    /* Claimed and taken in the same critical section as the count. */
    nova_aint_store(&q->pre_cancel_deliveries, 0);
}

/* Take `q`'s deliveries back off its owner's latch, and close the scope
 * for good: a delivery that arrives after this call counts nothing
 * (see nova_scope_arm_pre_cancel_locked). Idempotent — a second call
 * finds the closed mark and claims zero.
 *
 * The mark is set BEFORE the latch is read, and that order is what the
 * race with a late delivery needs. The two run each wholly inside the
 * owner's lock, so they are serialized: mark-then-claim first → the
 * delivery sees the mark and does nothing; delivery first → the claim
 * sees its count and takes it back. The delivery may still touch `q`
 * itself after the exit (the pre-existing stale-slot window of D442:
 * a cancel racing the scope's return dereferences a frame that is going
 * away) — this only makes sure it leaves nothing behind in the latch. */
static inline void nova_scope_release_pre_cancel(NovaFiberQueue* q) {
    if (!q) return;
    nova_abool_store(&q->pre_cancel_closed, true);
    /* Nothing was counted: the owner is not touched at all. */
    if (nova_aint_load(&q->pre_cancel_deliveries) == 0) return;
    if (!q->owner_scope || q->owner_slot < 0) return;
    nova_sched_pre_cancel_locked(q->owner_scope, q, nova_scope_release_pre_cancel_locked, NULL);
}

/* True while a cancel is waiting on (scope, slot): the next wait that
 * registers there must not block. */
static inline nova_bool nova_sched_pre_cancelled(NovaFiberQueue* scope, int slot) {
    if (!scope || slot < 0) return false;
    nova_bool hit = false;
    nova_sched_pre_cancel_lock(scope);
    NovaPreCancel* rec = nova_sched_pre_cancel_record(scope, slot);
    hit = rec && rec->count > 0;
    nova_sched_pre_cancel_unlock(scope);
    return hit;
}

/* [221.1 №2060] Count on the owner's slot one interrupt delivered by the
 * early-deadline timer of a `supervised(timeout:/deadline:)` block
 * (`_nova_early_dl_timer_cb`). The timer holds no pointer to the scope, only
 * its owner identity, so the count lives in the same per-slot record as the
 * pre-cancel latch and is read the same way -- by the direct wait parked on
 * that slot, right after it wakes. It is not a latch: nothing is released
 * for it, and a wait never acts on a count that was already there when it
 * started (`nova_sched_wait_mark`). */
static inline void nova_sched_arm_deadline_interrupt(NovaFiberQueue* owner, int slot) {
    if (!owner || slot < 0) return;
    nova_sched_pre_cancel_lock(owner);
    nova_sched_pre_cancel_ensure(owner, slot)->dl++;
    nova_sched_pre_cancel_unlock(owner);
}

/* [221.1 №2060] A DIRECT (non-`spawn`) wait written in the body of a
 * `supervised(cancel:/timeout:/deadline:)` block parks under the owner's
 * identity (D439/D442), and the block's cancel reaches it as an interrupt
 * ADDRESSED TO THAT SLOT: a counted pre-cancel delivery (a token's `cancel()`,
 * see above) or the deadline timer's count. Either must end the wait the way
 * the same wait ends for a spawned child whose scope was cancelled -- with a
 * CANCEL throw, so that nothing after it in the body runs (D442 "Границы";
 * the silent return of a direct-body `sleep` was the marker
 * `[M-supervised-direct-sleep-timeout-silent]`).
 *
 * `mark` is what `nova_sched_wait_mark` returned BEFORE the wait registered:
 * the deadline count is compared against it, so a count left by an earlier
 * interrupt of the same slot (another block, another op) is never mistaken
 * for this wait's. The pre-cancel count is a latch by design and needs no
 * mark: a cancelled block stays cancelled. */
static inline int nova_sched_wait_mark(NovaFiberQueue* scope, int slot) {
    if (!scope || slot < 0) return 0;
    int mark = 0;
    nova_sched_pre_cancel_lock(scope);
    NovaPreCancel* rec = nova_sched_pre_cancel_record(scope, slot);
    mark = rec ? rec->dl : 0;
    nova_sched_pre_cancel_unlock(scope);
    return mark;
}

/* [221.1 №2184] A timed block's deadline reaches its owner as a COUNT
 * (`dl`) plus one bare wake, and a wait absorbs the count by the mark it
 * takes at entry. That loses the interrupt whenever the deadline found the
 * owner between two waits of the same block -- woken by a notify or a
 * mutex handoff, not yet parked again: no wake to deliver, and the next
 * wait's fresh mark swallows the count. Measured on the Canopus 375 stall
 * carrier (spec_tests/conformance/standalone/p2184_chan_timeout_stall.nv):
 * 7606 of 7610 deliveries found the owner parked, the other 4 found it
 * running, and the two askers whose last delivery was of that kind never
 * returned from `recv()`. The block itself is the latch: while it is
 * published on the slot, its `fired` is read by every wait of the owner. */
static inline void nova_sched_dl_block_push(NovaFiberQueue* owner, int slot,
                                            void* block, void** saved) {
    if (!owner || slot < 0 || !block) { if (saved) *saved = NULL; return; }
    nova_sched_pre_cancel_lock(owner);
    NovaPreCancel* rec = nova_sched_pre_cancel_ensure(owner, slot);
    if (saved) *saved = rec->dl_block;
    rec->dl_block = block;
    nova_sched_pre_cancel_unlock(owner);
}
static inline void nova_sched_dl_block_pop(NovaFiberQueue* owner, int slot, void* saved) {
    if (!owner || slot < 0) return;
    nova_sched_pre_cancel_lock(owner);
    NovaPreCancel* rec = nova_sched_pre_cancel_record(owner, slot);
    if (rec) rec->dl_block = saved;
    nova_sched_pre_cancel_unlock(owner);
}

static inline nova_bool nova_sched_wait_interrupted(NovaFiberQueue* scope, int slot,
                                                    int mark) {
    if (!scope || slot < 0) return false;
    nova_bool hit = false;
    nova_sched_pre_cancel_lock(scope);
    NovaPreCancel* rec = nova_sched_pre_cancel_record(scope, slot);
    hit = rec && (rec->count > 0 || rec->dl != mark ||
                  (rec->dl_block != NULL &&
                   nova_aint_load(&((NovaEarlyDl*)rec->dl_block)->fired) != 0));
    nova_sched_pre_cancel_unlock(scope);
    return hit;
}

/* Throw the CANCEL for an interrupted direct wait -- unless the fiber is
 * inside a cleanup shield (D188 R3: cleanup completes, the cancel stays
 * latched and the next unshielded suspend point throws). Same kind, message
 * and shield rule as the post-wake checks of `_nova_sleep_via_libuv` /
 * `_nova_sleep_via_driver`. No reason: the slot knows the block's identity,
 * not its token. */
/* Registry 221.1 No.2146: the interrupt of a wait is NOT thrown where the
 * wait stands. The wait may run frames deep inside a layer (tls close ->
 * its backend -> Net.read); a throw from there skips the layer's protocol
 * and cleanup on the way to the block. The op finishes its own protocol,
 * returns by its contract (Err(Cancelled), a bare return for a sleep) and
 * leaves a note; the frame that owns the interrupted block delivers the
 * CANCEL right after the call it made (`NOVA_DIRECT_AFTER`, emitted by the
 * code generator after every call of such a frame). The note lives in the
 * coroutine's own storage (minicoro `storage`, NOVA_FIBER_NOTE_BYTES): it
 * is the fiber's and nothing else's. It was a thread-local first -- and
 * jumped to whatever fiber the thread ran next when the layer parked once
 * more before returning; then the fiber's (scope, slot) pre-cancel record --
 * and under M:N that pair is the WORKER's bookkeeping scope, one for all
 * the children the worker runs, so one child's note killed the next
 * (measured: supervised_deadline_test with one worker, 200 of 200). The
 * shield of D188 R3 is honoured where the CANCEL is thrown. */
static inline int* _nova_interrupt_note_slot(void) {
    mco_coro* co = mco_running();
    if (!co || !co->storage || co->storage_size < sizeof(int)) return NULL;
    return (int*)co->storage;
}

/* Leaves the note for the frame that owns the scope the running fiber
 * waits under -- for a wait that found its scope cancelled: at entry, or
 * on its exit when the scope was cancelled while it waited. The child of a
 * cancelled scope used to learn it by a throw from the wait; the note is
 * what tells its own frame to deliver the CANCEL now (a child that only got
 * `Err(Cancelled)` ran on into the rest of its body: measured on
 * supervised_deadline_test with one worker). */
/* The second word of the fiber's storage: how many waits of THIS fiber were
 * ended by the cancel of their scope and returned by their contract instead
 * of throwing. Counted where such a wait ends (the note branch of
 * nova_sched_wait_cancelled, the INTERRUPTED exit of a Condvar wait); read by
 * a primitive that runs a body on the fiber's behalf and has to tell a body
 * that RETURNED whether it was cut short (NovaBodyInterrupt,
 * sync_primitives.h). The note itself cannot tell: under the cancel mask it
 * may be standing since before the body began -- a cleanup runs because of
 * the cancel. The count is the fiber's own and is touched only while the
 * fiber runs; it starts at 0 with the fiber (nova_fiber_post_create clears
 * the whole storage). Registry 221.1, the cut body of Once.call_once under
 * the cancel mask. */
static inline int* _nova_interrupt_count_slot(void) {
    mco_coro* co = mco_running();
    if (!co || !co->storage || co->storage_size < 2 * (int)sizeof(int)) return NULL;
    return (int*)co->storage + 1;
}
static inline int nova_sched_interrupt_count(void) {
    int* count = _nova_interrupt_count_slot();
    return count ? *count : 0;
}
static inline void nova_sched_interrupt_count_next(void) {
    int* count = _nova_interrupt_count_slot();
    if (count) *count = *count + 1;
}

/* Takes the note of the fiber that runs now: 1 when there was one. */
static inline int nova_sched_note_take(void) {
    int* note = _nova_interrupt_note_slot();
    if (!note || !*note) return 0;
    *note = 0;
    return 1;
}

/* Rule V5 (docs/dev/mn-coding-conventions.md section 16.1, the owner's word of
 * 2026-12-08): code after an interrupted wait does not run -- the wait
 * leaves the body. The note is read only by a frame that OWNS the
 * interrupted block (NOVA_DIRECT_AFTER); nested frames get no check, so a
 * child whose body sleeps inside a plain function returned from the sleep
 * with a note nobody read and ran on (registry 221.1, probe
 * cancel-after-walk-sleep). One delivery for the wait of a cancelled
 * scope, decided by WHO waits, not by the call stack:
 *
 *   the fiber that owns the cancelled block waits (a wait written straight
 *       in its body, or reached from it through calls): the note. The
 *       block's own frame delivers the CANCEL after its call, and a layer
 *       the wait runs in finishes its protocol first (No.2146, D442: the
 *       owner's word of 2026-11-29, carrier r2146_layer_cleanup_before_delivery);
 *
 *   any other fiber (a child spawned into the block): the CANCEL is thrown
 *       right here, with the scope's reason. There is no owning frame in
 *       this fiber to deliver it, and the next statement must not run
 *       (Kotlin, Java: the cancellation unwinds the body).
 *
 * Under a cancel mask (D188 R3) neither happens: the cleanup completes, the
 * note stays for the owning frame, and the next unshielded suspend point of
 * the fiber throws. */
static inline int nova_sched_wait_in_owner(NovaFiberQueue* q) {
    mco_coro* co = mco_running();
    if (!co || !q) return 0;
    /* No owner identity: nothing can deliver to a frame, keep the note. */
    if (!q->owner_scope || q->owner_slot < 0) return 1;
    /* ACQUIRE pairs with the RELEASE store in nova_scope_alloc_slot, as in
     * nova_scope_chain_up. A scope outlives its children, so its owner pair
     * is a live link while a child of it runs. */
    int count = (int)__atomic_load_n(&q->owner_scope->count, __ATOMIC_ACQUIRE);
    if (q->owner_slot >= count) return 0;
    return q->owner_scope->fibers[q->owner_slot] == co;
}

/* Called by a wait that found `cancel_scope` (the scope it waits under)
 * cancelled: delivers as the doc above says. Does not return for a fiber
 * that does not own the scope and is not masked. */
static inline void nova_sched_wait_cancelled(NovaFiberQueue* cancel_scope) {
    mco_coro* co = mco_running();
    if (!co) return;
    if (nova_cancel_mask_load(co) == 0 && !nova_sched_wait_in_owner(cancel_scope)) {
        if (getenv("NOVA_DEBUG_DIRECT_THROW")) nova_dbg_dump_current_fiber("CANCEL thrown by the wait of a child");
        nova_throw_cancel_reason(nova_str_from_cstr("scope cancelled"),
                                 cancel_scope->cancel_reason_ptr);
        /* unreachable */
    }
    /* The note itself, not nova_sched_note_set: that one delivers a
     * cancelled scope through this function. */
    {
        int* note = _nova_interrupt_note_slot();
        if (note) *note = 1;
    }
    nova_sched_interrupt_count_next();
}

/* The cancelled scope the running fiber waits under, if any: the active
 * scope first, then the fiber's spawn-time parent -- the two nova_fiber_yield
 * reads. NULL when neither is cancelled. */
static inline NovaFiberQueue* nova_sched_fiber_cancelled_scope(void) {
    mco_coro* co = mco_running();
    if (!co) return NULL;
    NovaFiberQueue* s = _nova_active_scope;
    if (s && nova_abool_load(&s->cancel_requested)) return s;
    NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);
    s = base ? (NovaFiberQueue*)base->_nova_parent_scope : NULL;
    return (s && nova_abool_load(&s->cancel_requested)) ? s : NULL;
}

static inline void nova_sched_note_set(void) {
    /* The I/O and fs waits (net.c, fs.c) come here when their scope is
     * cancelled -- the op is through with its own state by then, as the
     * sleep is at its exit. Same delivery, by the same rule: the scope is
     * found the way nova_fiber_yield finds it (the active scope first, then
     * the fiber's spawn-time parent). A cancelled scope that is neither is
     * not this fiber's to be thrown for: the note, as before. */
    if (mco_running()) {
        NovaFiberQueue* s = nova_sched_fiber_cancelled_scope();
        if (s) {
            nova_sched_wait_cancelled(s);
            return;
        }
    }
    int* note = _nova_interrupt_note_slot();
    if (note) *note = 1;
}

static inline void nova_sched_wait_interrupt_note(NovaFiberQueue* scope, int slot,
                                                  int mark) {
    if (!nova_sched_wait_interrupted(scope, slot, mark)) return;
    nova_sched_note_set();
}

/* The form the generated code writes after a call: nothing is done unless a
 * note is pending. */
#define NOVA_DIRECT_AFTER() (void)(nova_sched_note_take() ? (nova_sched_direct_after(), 1) : 0)

static inline void nova_sched_direct_after(void) {
    if (nova_cancel_mask_load(mco_running()) != 0) return;
    if (getenv("NOVA_DEBUG_DIRECT_THROW")) nova_dbg_dump_current_fiber("CANCEL delivered by the owning frame");
    nova_throw_cancel_reason(nova_str_from_cstr("scope cancelled"), NULL);
    /* unreachable */
}


/* Регистрация handle + stop_cb для cancel-wake. ОБЯЗАТЕЛЬНО перед park'ом
 * для cancel-correctness (D93 contract). Lazy-allocates sched_state.
 *
 * Memory ordering (Plan 83.10.2 fix, iteration 2 — SEQ_CST):
 *   SEQ_CST store on pending_stop_cb emits mfence/xchg on x86, flushing
 *   Thread A's store buffer. This makes BOTH pending_handle (plain store
 *   before the atomic) AND pending_stop_cb globally visible before
 *   register_pending returns. The ACQUIRE-load in cancel_worker_fibers
 *   then sees both fields correctly.
 *
 *   RELEASE was insufficient on x86: __ATOMIC_RELEASE compiles to a
 *   plain store + compiler barrier (no mfence). Stores may remain in
 *   Thread A's store buffer and not be visible to Thread B's ACQUIRE
 *   load. This is NOT a happens-before violation in the C memory model —
 *   if Thread B reads before Thread A's store is committed, the C model
 *   says the behaviour is well-defined (Thread B simply sees the old
 *   value). But that old value (NULL) causes the cancel to miss the
 *   stop_cb.
 *
 *   Background: pending_stop_cb is written AFTER nova_scope_alloc_slot's
 *   RELEASE store of count. The ACQUIRE on count in cancel_worker_fibers
 *   only synchronises writes that precede the count RELEASE — not these
 *   later writes. Without SEQ_CST on pending_stop_cb the read in
 *   cancel_worker_fibers can return NULL when stores are still in the
 *   store buffer (classic "heisenbug" cured by fprintf's implicit
 *   full-fence via stdio mutex → mfence). */
static inline void nova_sched_register_pending(NovaFiberQueue* scope, int slot,
                                                void* handle,
                                                NovaSchedStopCb stop_cb) {
    if (!scope || slot < 0) return;
    NovaSchedState* st = nova_sched_get_state(scope);
    if (slot >= st->capacity) {
        nova_sched_grow_state(scope, slot + 1);
    }
    /* Write handle BEFORE stop_cb with SEQ_CST so the mfence/xchg on x86
     * flushes Thread A's store buffer, making pending_handle AND pending_stop_cb
     * globally visible before register_pending returns. RELEASE was insufficient
     * on x86 (compiler-only barrier, no mfence — store stays in store buffer).
     * The ACQUIRE-load in cancel_worker_fibers then correctly sees both fields.
     * Plan 83.10.2 fix iteration 2. */
    /* Ф.1b: pending_handle and pending_stop_cb now live in SEPARATE chunk
     * directories (different base arrays / cache lines). The SEQ_CST store on
     * pending_stop_cb still ORDERS THEM GLOBALLY: on x86 it emits mfence/xchg
     * which drains the WHOLE store buffer (not just one array), so the
     * preceding plain pending_handle store is globally visible before
     * register_pending returns. Do NOT colocate them or weaken the SEQ_CST. */
    *nova_sched_pending_handle_at(st, slot) = handle;
    __atomic_store(nova_sched_pending_stop_cb_at(st, slot), &stop_cb, __ATOMIC_SEQ_CST);
    /* [221.1 #2050] The publish above comes FIRST, the latch read SECOND —
     * the registration half of the protocol described above the
     * nova_sched_pre_cancel_* helpers. A cancel counted before this read
     * found nothing to interrupt; deliver it now, to the op that just
     * registered, exactly as nova_sched_cancel_pending_slot would have.
     * No wake on a SYNC stop_cb: this fiber is running, not parked, and the
     * ASYNC ones wake from their own close_cb. */
    if (handle && stop_cb && nova_sched_pre_cancelled(scope, slot)) {
        stop_cb(handle);
    }
}

/* Снять регистрацию. Должно вызываться ПОСЛЕ wake (любой — normal либо
 * cancel), перед cancel-check. Idempotent.
 *
 * Memory ordering: RELEASE-clear of stop_cb ensures a concurrent
 * cancel_worker_fibers reading ACQUIRE sees NULL and skips this slot,
 * preventing a stale call after the fiber has already resumed. */
static inline void nova_sched_unregister_pending(NovaFiberQueue* scope, int slot) {
    if (!scope || slot < 0) return;
    NovaSchedState* st = nova_sched_find_state(scope);
    if (st && slot < nova_sched_cap_acq(st)) {
        NovaSchedStopCb _null_cb = NULL;
        /* Correction #7: PRESERVE the SEQ_CST register-side store on pending_stop_cb;
         * the RELEASE-clear here is the mirror that lets a concurrent cancel ACQUIRE-
         * read NULL and skip this slot. Do NOT weaken either (Plan 83.10.2 heisenbug). */
        __atomic_store(nova_sched_pending_stop_cb_at(st, slot), &_null_cb, __ATOMIC_RELEASE);
        *nova_sched_pending_handle_at(st, slot) = NULL;
        /* Plan 83-go-cmn Ф.2 (replaces the deleted pending_wake reset — correction
         * #5/#3): clear the cancel-reachability bit + the parked_co carrier at the
         * canonical end-of-wait choke point. A cross-thread waker (driver Ф.3/Ф.4)
         * can fire AFTER the worker satisfied the done-predicate and returned via
         * the park_until fast-path (which never enters gopark, so its NIL-reset is
         * skipped). A stale node in the wait registry would make the NEXT wait on this slot
         * (same fiber's next chained blocking/sleep, or another fiber after slot
         * reuse) cancel-reachable for a wait that already completed. The fiber is
         * already running past its park, so dropping a concurrent wake is correct.
         * The fiber's word is RUNNING again after gopark's return; nothing
         * slot-indexed remains for it to strand. The fiber takes its own
         * node back (the running fiber is the one that registered here). */
        _nova_park_leave_checked(scope, slot);
    }
}

/* ─── Cancel wake-all (Plan 83.4.5.1, 2026-05-23) ─────────────────────
 *
 * Walks scope's slots; для каждого registered waiting fiber'а вызывает
 * `nova_sched_wake_registered` который claims the node + (если scope под M:N)
 * вызывает `dispatch_ready` callback для re-queue в worker deque.
 *
 * Применяется ПОСЛЕ `nova_sched_cancel_all_pending` в cancel-flow для
 * обработки слотов, где stop_cb был SYNC либо bare-park (parked-флаг
 * cleared cancel_all_pending'ом, но dispatch_ready НЕ был вызван →
 * worker под M:N не знает что fiber готов к re-pop).
 *
 * Также покрывает fiber'ы parked через `nova_sched_park_until` predicate
 * loop'е без registered stop_cb — `_is_done_or_cancelled` predicate на
 * след. iter увидит `cancel_requested` и вернёт true → park exit'ит.
 *
 * Idempotent: a slot with no node registered is a no-op for that slot.
 *
 * Memory ordering: caller (nova_cancel_token_cancel_reason) публикует
 * `cancel_requested = true` через atomic-store (Plan 83.4.3 B5)
 * ДО этого вызова. Каждый fiber on park-loop check'ает
 * `cancel_requested` ACQUIRE-load'ом → видит флаг.
 *
 * Cross-runtime parity:
 *   - Go `context/context.go::cancelCtx.cancel` — closes `done` channel
 *     (broadcast to all waiters).
 *   - tokio `CancellationTokenState::cancel` → `notify_waiters()` —
 *     unparks all wakers зарегистрированных через `cancelled().await`.
 *   - Kotlin `JobSupport.cancelInternal` — iterates child list, cancels each.
 */
static inline void nova_scope_cancel_wake_all(NovaFiberQueue* scope) {
    if (!scope) return;
    NovaSchedState* st = nova_sched_find_state(scope);
    if (!st) return;
    int _cap = nova_sched_cap_acq(st);
    int _cnt = __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE);
    int n = _cnt < _cap ? _cnt : _cap;
    for (int i = 0; i < n; i++) {
        /* Idempotent: the claim is the filter -- a slot with no node
         * registered is a no-op under the registry lock, and a node is
         * claimed by one wake only. Under bootstrap (dispatch_ready ==
         * NULL) the dispatch tail pokes the driver; under M:N it pushes
         * into a worker deque. */
        nova_sched_wake_registered(scope, i);
    }
}

/* ─── Cancel-flow integration: вызывается из nova_cancel_token_cancel ── */

/* Trigger all pending stop_cb's for scope. Cancel-during-park flow по D93:
 *
 * Ф.8 contract: stop_cb возвращает NovaStopMode:
 *  - SYNC:  handle полностью cleaned после stop_cb return → unpark
 *           immediate, fiber resume'ится сразу, видит cancel_requested,
 *           throw'ает "scope cancelled".
 *  - ASYNC: stop_cb лишь инициировал close → fiber остаётся parked,
 *           backend (uv close_cb / waitlist removal) сделает wake
 *           когда handle полностью released. После backend wake fiber
 *           resume'ится, видит cancel_requested, throw'ает.
 *
 * Slots без registered handle (stop_cb == NULL): unpark unconditional —
 * fiber park'нулся через bare nova_sched_park без блокирующей операции
 * (нештатный flow), нет smart-cleanup. */
static inline void nova_sched_cancel_all_pending(NovaFiberQueue* scope) {
    NovaSchedState* st = nova_sched_find_state(scope);
    if (!st) return;
    /* Iterate min(scope->count, st->capacity). Если spawn_into добавил
     * slots но sched-state ещё не grow'нулся — нечего отменять (никто
     * не park'ался). */
    int _cap = nova_sched_cap_acq(st);
    int _cnt = __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE);
    int n = _cnt < _cap ? _cnt : _cap;
    for (int i = 0; i < n; i++) {
        NovaSchedStopCb _cb;
        __atomic_load(nova_sched_pending_stop_cb_at(st, i), &_cb, __ATOMIC_ACQUIRE);
        void* _hdl = *nova_sched_pending_handle_at(st, i);  /* visible after ACQUIRE on _cb */
        if (_cb && _hdl) {
            NovaStopMode mode = _cb(_hdl);
            if (mode == NOVA_STOP_SYNC) {
                /* SYNC: unpark immediate + dispatch_ready re-queue в worker
                 * deque (если scope под M:N). Plan 83.4.5.1 fix: до этого
                 * только parked[i]=false — worker не знал, fiber остался
                 * не-re-popped → drain hang. The claim of the node and the
                 * wake's election are one critical section, then dispatch. */
                nova_sched_wake_registered(scope, i);
            }
            /* ASYNC: НЕ unpark'аем — backend сделает wake через close_cb
             * (для sleep) либо waitlist-removal callback (для channels). */
        } else if (nova_sched_parked_load(st, i)) {
            /* Park без registered stop_cb (bare park) — unpark
             * unconditional + dispatch_ready. */
            nova_sched_wake_registered(scope, i);
        }
    }
}

/* Plan 221.1 №165: same per-slot protocol as the loop body of
 * nova_sched_cancel_all_pending above, but targeting exactly ONE
 * (scope, slot) instead of every slot of `scope`. Used when a DIFFERENT
 * NovaFiberQueue's cancel/deadline needs to interrupt an op that a
 * coroutine parked under `scope`'s bookkeeping while directly (no `spawn`)
 * executing another, lexically nested/enclosing `supervised{}` block's body
 * — see fibers.h `owner_scope`/`owner_slot` field doc and
 * nova_scope_deliver_cancel / nova_scope_arm_early_deadline. Purely
 * additive/read-then-act on WHATEVER is currently, validly registered at
 * that slot — same safety envelope as nova_sched_cancel_all_pending itself
 * (a slot with nothing genuinely parked, or a stale/reused slot belonging
 * to an unrelated LATER fiber, is a safe no-op / at worst a spurious wake
 * that the target op's own predicate re-check absorbs — the claim of an
 * empty cell does nothing). Does NOT touch `scope->cancel_requested` — the
 * caller (a DIFFERENT scope) has its own cancellation state; this only
 * delivers the stop_cb/wake side-effect. */
static inline void nova_sched_cancel_pending_slot(NovaFiberQueue* scope, int slot) {
    if (!scope || slot < 0) return;
    NovaSchedState* st = nova_sched_find_state(scope);
    if (!st) return;
    int _cap = nova_sched_cap_acq(st);
    int _cnt = __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE);
    int n = _cnt < _cap ? _cnt : _cap;
    if (slot >= n) return;
    NovaSchedStopCb _cb;
    __atomic_load(nova_sched_pending_stop_cb_at(st, slot), &_cb, __ATOMIC_ACQUIRE);
    void* _hdl = *nova_sched_pending_handle_at(st, slot);  /* visible after ACQUIRE on _cb */
    if (_cb && _hdl) {
        NovaStopMode mode = _cb(_hdl);
        if (mode == NOVA_STOP_SYNC) {
            nova_sched_wake_registered(scope, slot);
        }
        /* ASYNC: backend (close_cb / waitlist-removal) wakes later, as usual. */
    } else if (nova_sched_parked_load(st, slot)) {
        /* Bare park (no registered stop_cb) — unpark unconditional. */
        nova_sched_wake_registered(scope, slot);
    }
}

/* ─── Introspection ──────────────────────────────────────────── */

static inline int nova_sched_count_alive(NovaFiberQueue* scope) {
    if (!scope) return 0;
    int count = 0;
    int _cnt = __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE);
    for (int i = 0; i < _cnt; i++) {
        if (scope->fibers[i] != NULL && mco_status(scope->fibers[i]) != MCO_DEAD) {
            count++;
        }
    }
    return count;
}

static inline int nova_sched_count_parked(NovaFiberQueue* scope) {
    if (!scope) return 0;
    NovaSchedState* st = nova_sched_find_state(scope);
    if (!st) return 0;
    int count = 0;
    int _cap = nova_sched_cap_acq(st);
    int _cnt = __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE);
    int n = _cnt < _cap ? _cnt : _cap;
    for (int i = 0; i < n; i++) {
        /* Plan 83-go-cmn Ф.2 review hardening: conjoin park_state==WAIT (as
         * supervised_step's liveness gates do). The transient window
         * registered && park_state==DISPATCHED (a waker left its token, the
         * dispatch is in flight) is "alive, not parked"; counting it as parked over-reports.
         * Introspection-only; does not affect park/wake correctness. */
        if (scope->fibers[i] != NULL
            && mco_status(scope->fibers[i]) != MCO_DEAD
            && nova_sched_parked_load(st, i)
            && (nova_park_state_load(scope->fibers[i]) == NOVA_PARK_WAIT
                || nova_park_state_load(scope->fibers[i]) == NOVA_PARK_DESC)) {
            count++;
        }
    }
    return count;
}

static inline int nova_sched_count_ready(NovaFiberQueue* scope) {
    return nova_sched_count_alive(scope) - nova_sched_count_parked(scope);
}

#ifdef __cplusplus
}
#endif

#endif /* NOVA_RT_SCHED_H */
