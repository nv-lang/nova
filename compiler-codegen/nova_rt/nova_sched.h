#ifndef NOVA_RT_SCHED_H
#define NOVA_RT_SCHED_H

#include <stdio.h>    /* fprintf — abort-path diagnostics (grow_state/get_state/park/gopark) */
#include <stdlib.h>   /* abort — invariant-violation fail-fast */
#include "test_park_door.h"  /* Vela W1: park-core test door state */
#include <time.h>     /* nanosleep — the test door's hold (fixtures only) */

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
 * через MO_RELEASE/MO_ACQUIRE на parked[].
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
 * &parked[slot] is never invalidated (this is what closes the torn-pointer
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
        if (__atomic_load_n(&st->parked_chunks[c], __ATOMIC_ACQUIRE) != NULL) {
            continue;  /* already published by us or a peer */
        }
        nova_bool*       nc_parked  = (nova_bool*)nova_alloc(sizeof(nova_bool) * NOVA_SCHED_CHUNK);
        void**           nc_handle  = (void**)nova_alloc(sizeof(void*) * NOVA_SCHED_CHUNK);
        NovaSchedStopCb* nc_stop_cb = (NovaSchedStopCb*)nova_alloc(sizeof(NovaSchedStopCb) * NOVA_SCHED_CHUNK);
        /* Plan 83-go-cmn Ф.2: parked_co directory replaces the deleted pending_wake. */
        mco_coro**       nc_pco     = (mco_coro**)nova_alloc(sizeof(mco_coro*) * NOVA_SCHED_CHUNK);
        if (!nc_parked || !nc_handle || !nc_stop_cb || !nc_pco) {
            fprintf(stderr, "nova: nova_sched_grow_state: nova_alloc failed\n");
            abort();
        }
        for (int o = 0; o < NOVA_SCHED_CHUNK; o++) {
            nc_parked[o]  = false;
            nc_handle[o]  = NULL;
            nc_stop_cb[o] = NULL;
            nc_pco[o]     = NULL;
        }
        /* CAS-publish parked_chunks[c] first; that single index is the
         * "ownership token" for this chunk index. Whoever wins it publishes
         * its sibling chunks (handle/stop_cb/parked_co) too. RELEASE on success
         * so the zero-inited elements are visible to an ACQUIRE reader. */
        nova_bool* expected_null = NULL;
        if (__atomic_compare_exchange_n(
                &st->parked_chunks[c], &expected_null, nc_parked,
                false, __ATOMIC_RELEASE, __ATOMIC_ACQUIRE)) {
            /* Won this chunk index: publish the 3 siblings (RELEASE). */
            __atomic_store_n(&st->pending_handle_chunks[c], nc_handle, __ATOMIC_RELEASE);
            __atomic_store_n(&st->pending_stop_cb_chunks[c], nc_stop_cb, __ATOMIC_RELEASE);
            __atomic_store_n(&st->parked_co_chunks[c], nc_pco, __ATOMIC_RELEASE);
        }
        /* Lost the CAS (peer published first) OR sibling slots may already be
         * populated by the winner: in either case our 4 freshly-allocated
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
     * all 4 chunk directories are already all-NULL and capacity==0. No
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


/*
 * the per-fiber `_nova_park_state` (NIL/WAIT/READY/DISPATCHED), addressed BY
 * co-pointer. This REPLACES the entire Plan 83.11 pending_wake t1/t3 dance +
 * the parked[] CAS dispatch gate. parked[] is DEMOTED to a cancel-reachability
 * filter; parked_co[] carries the genuinely-parked co for cancel-by-co.
 *
 * See fence_plan in tmp_f2_design.json for the full lost-wakeup-free proof.
 * Ordering summary:
 *   gopark:  G0 fiber_state PARKED (RELEASE) → G1 park_state WAIT (SEQ_CST,
 *            publishes PARKED too) → G2 stash unlockf TLS → G3 commit-recheck
 *            CAS READY->DISPATCHED (ACQ_REL/ACQUIRE): success ⇒ ready-before-park
 *            (run unlockf INLINE + clear unlockf TLS + restore IDLE + RETURN,
 *            no yield); failure ⇒ ALWAYS mco_yield.
 *   goready: R1 base=user_data → R2 CAS WAIT->DISPATCHED (win WITHOUT
 *            dispatch — the parking fiber's worker has not finished
 *            descheduling yet; its post-resume recheck in nova_resume_fiber
 *            observes DISPATCHED and completes the dispatch itself, and that
 *            program order is the only edge publishing the fiber's saved
 *            TLS/effect-snapshot to the next resumer) | R2b CAS
 *            DESC->DISPATCHED (fiber fully descheduled — winner dispatches:
 *            fiber_state PARKED->IDLE, clear parked[slot], dispatch_ready)
 *            | R3 CAS NIL->READY (ready-before-park latch) | R4 else no-op
 *            (idempotent).
 *   The latch is kept by BOTH gopark paths: the predicate path through
 *   G3, the bare path by the exchange of G1 itself (a bare park has no
 *   completion to re-check, so READY alone brings it back as a spurious
 *   wake; registry 221.1, park core).
 *
 * NOTE: the unlockf is run by the SCHEDULER (runtime.c / supervised_step) AFTER
 * the fiber yields — gopark only STASHES it (G2). G1=WAIT (SEQ_CST) is the
 * publish that orders against the unlock; gopark itself does NOT unlock on the
 * yield path (only on the G3 ready-before-park fast-path, where it self-drains
 * the single non-stack TLS slot to avoid a stale double-unlock).
 *
 * NOVA_PARK_DESC (221.1 park/wake TSan sweep, TLS class): "committed AND fully
 * descheduled" — stored by the resuming worker (nova_resume_fiber) AFTER the
 * fiber's TLS save, BEFORE the deferred park-unlock's waker can dispatch. It
 * closes two holes of the WAIT-only protocol, both TSan-confirmed on
 * nvchan_select_mn_stress / nvchan_select_cancel:
 *   (a) TLS save/restore race — a cross-thread waker (cancel walk, chan send
 *       to a park_until waiter: no lock handoff) could win WAIT->DISPATCHED
 *       and dispatch while the old worker was still writing the fiber's saved
 *       TLS; the new worker's restore then raced the save (torn fail_top/
 *       interrupt_top/effect snapshot). Now the pre-deschedule winner defers
 *       the dispatch to the worker's recheck (program order), and the
 *       post-deschedule winner is ordered by DESC's release/acquire.
 *   (b) dispatch-while-RUNNING drop — a waker winning WAIT->DISPATCHED before
 *       the fiber reached mco_yield's context switch dispatched a coroutine
 *       whose mco state was not yet SUSPENDED; the popping worker's
 *       nova_resume_fiber entry check (!= SUSPENDED ⇒ not owned) then DROPPED
 *       the queue entry and the fiber parked forever (lost wakeup). With DESC
 *       the only direct-dispatch path (R2b) requires the worker's DESC store,
 *       which happens strictly after mco_resume returned (state SUSPENDED). */

/* The dispatch tail of a WON wake election (R2b winner, or the descheduling
 * worker completing an R2 win). Consistency order (review correction #4):
 *   (2) fiber_state PARKED->IDLE
 *   (3) clear parked[slot] (cancel-reachability bit) + parked_co[slot]
 *   (4) dispatch_ready(co)
 * Liveness gates that read parked[] must treat park_state==DISPATCHED as
 * 'alive, requeue-in-flight', NOT 'gone' (correction #4 / supervised_step). */
static inline void _nova_goready_dispatch(mco_coro* co, NovaSpawnCtxBase* base) {
    NovaFiberQueue* scope = base->_nova_fiber_scope;
    int slot = base->_nova_worker_slot;
    if (mco_status(co) != MCO_DEAD) {
        nova_fiber_state_store(co, NOVA_FIBER_STATE_IDLE);
    }
    if (scope && slot >= 0) {
        NovaSchedState* st = nova_sched_find_state(scope);
        if (st && slot < nova_sched_cap_acq(st)) {
            /* Clear the cancel-reachability bit AFTER winning the election but
             * BEFORE dispatch (correction #4). SEQ_CST keeps it ordered w.r.t.
             * a concurrent alloc_slot skip-stale read + a racing cancel walk. */
            bool exp_t = true;
            __atomic_compare_exchange_n(
                (volatile bool*)nova_sched_parked_at(st, slot), &exp_t, false,
                false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE);
            mco_coro** pco = nova_sched_parked_co_at(st, slot);
            if (pco) __atomic_store_n(pco, (mco_coro*)NULL, __ATOMIC_RELEASE);
        }
    }
    if (scope && scope->dispatch_ready && mco_status(co) != MCO_DEAD) {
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

/* nova_goready(co): the by-co single-winner wake. Idempotent. Safe to call
 * from any thread / libuv callback. `co` MUST be the genuinely-parked fiber
 * (resolved via parked_co[] or held by the primitive's waiter), NEVER
 * re-derived from scope->fibers[slot] on the cancel path. */
static inline void nova_goready(mco_coro* co) {
    if (!co) return;
    NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);
    if (!base) return;  /* legacy fiber без base — no latch; cannot have gopark'd */
    /* Use the state observed by a failed CAS for the next election.
     * A park can publish WAIT while we are trying to latch NIL->READY. */
    int32_t expected = nova_park_state_load(co);
    for (;;) {
        if (expected == NOVA_PARK_NIL) {
            if (__atomic_compare_exchange_n(&base->_nova_park_state, &expected,
                                            NOVA_PARK_READY, false,
                                            __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
                return;
            }
            continue;
        }
        if (expected == NOVA_PARK_WAIT) {
            /* Win WITHOUT dispatching: the parking fiber's worker is still
             * between mco_yield and its post-resume TLS save. Its recheck
             * (nova_resume_fiber) observes DISPATCHED and dispatches itself;
             * dispatching here would race the TLS save and could enqueue a
             * not-yet-SUSPENDED coroutine (see the DESC note above). */
            if (!__atomic_compare_exchange_n(&base->_nova_park_state, &expected,
                                             NOVA_PARK_DISPATCHED, false,
                                             __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
                continue;
            }
            return;
        }
        if (expected == NOVA_PARK_DESC) {
            /* Fully descheduled: safe to dispatch here. */
            if (!__atomic_compare_exchange_n(&base->_nova_park_state, &expected,
                                             NOVA_PARK_DISPATCHED, false,
                                             __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
                continue;
            }
            _nova_goready_dispatch(co, base);
            return;
        }
        return;  /* READY / DISPATCHED — idempotent no-op */
    }

}

/* ─── Test door (Vela W1, registry 221.1 park core) ──────────────────
 *
 * Three points, each without a runtime event a fixture could order its
 * steps by. The door is armed for one fiber's (scope, slot) and fires
 * once; `armed == 0` costs one acquire load. Fixtures only.
 *
 *  - BEFORE_WAIT (park_door_arm(1)): after the fiber published its slot,
 *    before the WAIT commit. The hook plays the cross-thread waker that
 *    arrives in that window and finds NIL: it latches READY on the parking
 *    fiber itself (nova_goready's R3, no dispatch) -- what the cancel
 *    fan-out's nova_scope_cancel_wake_all does to a fiber it no longer
 *    reaches. Then it HOLDS the parking fiber's thread (nanosleep loop,
 *    10 s at most) until the fixture calls park_door_release(): without
 *    the hold the other fiber's wake lands after the commit in practice,
 *    and the window is never reached. The hold blocks a worker thread,
 *    so a fixture may hold only a fiber whose partner runs elsewhere
 *    (the supervised body runs on the main thread).
 *  - BEFORE_MARK (park_door_arm(2)): after the caller's register_pending,
 *    before the slot is published. The hook records what parked_co[slot]
 *    holds there (OBS_STALE: another fiber) and plays the cancel that
 *    reaches the slot in that window (nova_sched_cancel_pending_slot, the
 *    per-slot body of the cancel fan-out).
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
 *    which the next fiber of that queue reuses the slot. */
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
    if (_nova_test_park_door_state.scope != (void*)scope ||
        _nova_test_park_door_state.slot != slot) return;
    int obs = NOVA_TEST_PARK_DOOR_OBS_FIRED;
    if (point == NOVA_TEST_PARK_DOOR_BEFORE_WAIT ||
        point == NOVA_TEST_PARK_DOOR_TOKEN_CANCEL) {
        int releases = __atomic_load_n(&_nova_test_park_door_state.releases, __ATOMIC_ACQUIRE);
        int waits = point == NOVA_TEST_PARK_DOOR_TOKEN_CANCEL ? 20000 : 10000;
        __atomic_store_n(&_nova_test_park_door_state.held, 1, __ATOMIC_RELEASE);
        if (point == NOVA_TEST_PARK_DOOR_BEFORE_WAIT) {
            nova_goready(co);
        } else {
            obs |= NOVA_TEST_PARK_DOOR_OBS_HELD;
        }
        __atomic_store_n(&_nova_test_park_door_state.armed, 0, __ATOMIC_RELEASE);
        __atomic_store_n(&_nova_test_park_door_state.observations, obs, __ATOMIC_RELEASE);
        struct timespec tick = { 0, 50 * 1000 };
        for (int waited = 0; waited < waits; waited++) {
            if (__atomic_load_n(&_nova_test_park_door_state.releases, __ATOMIC_ACQUIRE) != releases) break;
            nanosleep(&tick, NULL);
        }
        if (point == NOVA_TEST_PARK_DOOR_TOKEN_CANCEL) obs = NOVA_TEST_PARK_DOOR_OBS_FIRED;
        __atomic_store_n(&_nova_test_park_door_state.held, 0, __ATOMIC_RELEASE);
        __atomic_store_n(&_nova_test_park_door_state.observations, obs, __ATOMIC_RELEASE);
    if (point == NOVA_TEST_PARK_DOOR_BEFORE_WAIT) {
        int releases = __atomic_load_n(&_nova_test_park_door_state.releases, __ATOMIC_ACQUIRE);
        __atomic_store_n(&_nova_test_park_door_state.held, 1, __ATOMIC_RELEASE);
        nova_goready(co);
        __atomic_store_n(&_nova_test_park_door_state.armed, 0, __ATOMIC_RELEASE);
        __atomic_store_n(&_nova_test_park_door_state.observations, obs, __ATOMIC_RELEASE);
        struct timespec tick = { 0, 50 * 1000 };
        for (int waited = 0; waited < 10000; waited++) {
            if (__atomic_load_n(&_nova_test_park_door_state.releases, __ATOMIC_ACQUIRE) != releases) break;
            nanosleep(&tick, NULL);
        }
        __atomic_store_n(&_nova_test_park_door_state.held, 0, __ATOMIC_RELEASE);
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
    _nova_test_park_door_state.scope = (void*)_nova_active_scope;
    _nova_test_park_door_state.slot  = _nova_active_slot;
    /* Point 3 adds its bit to what is already there: a fixture arms it
     * while the report of point 1 is still waiting for its reader. */
    if (point != NOVA_TEST_PARK_DOOR_SLOT_FREED && point != NOVA_TEST_PARK_DOOR_DEADLINE_FIRE)
        _nova_test_park_door_state.observations = 0;
    if (point != NOVA_TEST_PARK_DOOR_SLOT_FREED) _nova_test_park_door_state.observations = 0;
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

/* Let go of the fiber the door holds at point 1. */
static inline nova_unit nova_fn_park_door_release(void) {
    __atomic_fetch_add(&_nova_test_park_door_state.releases, 1, __ATOMIC_ACQ_REL);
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
    /* G0: fiber_state RUNNING -> PARKED (RELEASE). Ordered BEFORE G1 so the
     * SEQ_CST G1 store publishes PARKED too (single coherent observation point
     * for goready's R2 PARKED->IDLE — review fence_hazard #1). */
    nova_fiber_state_store(co, NOVA_FIBER_STATE_PARKED);
    _nova_test_park_door(NOVA_TEST_PARK_DOOR_BEFORE_WAIT, _nova_active_scope,
                         _nova_active_slot, co);
    /* G1 publishes PARKED before a waker can win WAIT->DISPATCHED. */
    if (pred) {
        /* Acquire a READY latch that raced the commit, then read the actual
         * completion state. A stale latch alone cannot complete this wait. */
        nova_park_state_xchg(co, NOVA_PARK_WAIT);
        if (pred(pred_ctx) &&
            nova_park_state_cas(co, NOVA_PARK_WAIT, NOVA_PARK_DISPATCHED,
                                __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
            nova_fiber_state_store(co, NOVA_FIBER_STATE_RUNNING);
            nova_park_state_store(co, NOVA_PARK_NIL, __ATOMIC_RELEASE);
            if (unlock_fn) unlock_fn(unlock_arg);
            return;
        }
        /* If a waker won the CAS, its queue entry requires this yield. */
    } else {
        /* The bare park takes the latch the same way (registry 221.1, park
         * core). It used to store WAIT over a READY latch: a wake that
         * arrived in the window between the slot's publication and this
         * commit -- the cancel fan-out latches exactly so -- was consumed
         * (on READY its later passes are no-ops) and then overwritten, and
         * the fiber slept with nothing left to dispatch it. Exchange, and
         * on READY come back without the yield. The return is a spurious
         * wake for the caller: a bare park is always re-checked after
         * (channels.h loops under its lock), which is the documented
         * contract. The lock is released here, by the fiber that took it,
         * exactly as on the predicate path. */
        if (nova_park_state_xchg(co, NOVA_PARK_WAIT) == NOVA_PARK_READY) {
            nova_fiber_state_store(co, NOVA_FIBER_STATE_RUNNING);
            nova_park_state_store(co, NOVA_PARK_NIL, __ATOMIC_RELEASE);
            if (unlock_fn) unlock_fn(unlock_arg);
            return;
        }
    }
    _nova_park_unlock_fn  = unlock_fn;
    _nova_park_unlock_arg = unlock_arg;
    /* Plan 201 Ф.2: this IS the scheduling point (control leaves this fiber
     * here) — tripwire for the "ambient TLS staging slot with no-scheduling-
     * window invariant" defect class (see effects.h doc-comment above
     * nova_assert_no_ambient_error_staging). Debug-only, no-op in release. */
    NOVA_ASSERT_NO_AMBIENT_ERROR_STAGING();
    mco_yield(co);
    /* Resumed. Clear the TLS the scheduler already drained (yield path). */
    _nova_park_unlock_fn  = NULL;
    _nova_park_unlock_arg = NULL;
    /* Reopen the latch for the next wait after the dispatch has resumed us. */
    nova_park_state_store(co, NOVA_PARK_NIL, __ATOMIC_RELEASE);
}

/* ─── (scope,slot)-addressed park/wake shims over gopark/goready ──────
 *
 * These keep the existing (scope,slot) call surface (channels, sync, sleep,
 * select, net.c, driver, cancel) unchanged — only the WAKE LVALUE is
 * substituted (nova_sched_wake → nova_goready). They (a) publish parked[slot]
 * (cancel-reachability) + parked_co[slot] (cancel-by-co carrier) before parking,
 * and (b) route the wake by-co. The single-winner election + ready-before-park
 * latch are entirely on _nova_park_state inside gopark/goready. */

/* Set the per-slot cancel-reachability bit + the parked_co carrier for `co`.
 * Must run BEFORE the gopark commit so a racing cancel walk can resolve co.
 * parked[] SEQ_CST mirrors the old commit fence; parked_co[] is RELEASE
 * (read with ACQUIRE on the cancel/wake path; the WAIT election still guards
 * races). */
static inline void _nova_park_mark_slot(NovaFiberQueue* scope, int slot, mco_coro* co) {
    NovaSchedState* st = nova_sched_get_state(scope);
    if (slot < nova_sched_cap_acq(st)) {
        mco_coro** pco = nova_sched_parked_co_at(st, slot);
        if (pco) __atomic_store_n(pco, co, __ATOMIC_RELEASE);
    }
    __atomic_store_n((volatile bool*)nova_sched_parked_at(st, slot), true, __ATOMIC_SEQ_CST);
}

/* Clear the per-slot cancel-reachability bit on the normal (self) return path;
 * the goready winner already cleared it on the wake path (idempotent here). */
static inline void _nova_park_clear_slot(NovaFiberQueue* scope, int slot) {
    NovaSchedState* st = nova_sched_find_state(scope);
    if (st && slot < nova_sched_cap_acq(st)) {
        bool exp_t = true;
        __atomic_compare_exchange_n(
            (volatile bool*)nova_sched_parked_at(st, slot), &exp_t, false,
            false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE);
        /* The fiber that published its pointer takes it back with the
         * flag: the slot then names nobody, and a wake by slot that reads
         * it after the flag finds NULL. Flag first, pointer second -- the
         * mirror of _nova_park_mark_slot (pointer, then flag), so a wake
         * that reads the flag true reads a pointer at least as new.
         * (registry 221.1, park core; it used to clear the flag only and
         * leave the pointer to whatever the slot's next user found.) */
        mco_coro** pco = nova_sched_parked_co_at(st, slot);
        if (pco) __atomic_store_n(pco, (mco_coro*)NULL, __ATOMIC_RELEASE);
    }
}

/* Park current fiber on (scope, slot). Returns when nova_sched_wake(scope,slot)
 * (or a cancel goready) dispatches us. Не вызывать из не-fiber кода. */
static inline void nova_sched_park(NovaFiberQueue* scope, int slot) {
    if (!scope || slot < 0 || slot >= __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE)) {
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
            "nova: blocking operation attempted with no reserved fiber-slot "
            "in this scope (scope=%p count=%d slot=%d) -- a scope only has "
            "slots for its self-registered body (nova_scope_alloc_body_self_slot) "
            "and for spawn'd children; this pair is neither, which means the "
            "TLS (_nova_active_scope,_nova_active_slot) is stale for the "
            "scope actually being blocked in. See Plan 221.1 #162 / "
            "spec/decisions/06-concurrency.md.\n",
            (void*)scope, scope ? __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE) : -1, slot);
        abort();
    }
    mco_coro* co = mco_running();
    if (!co) {
        fprintf(stderr, "nova: nova_sched_park: not in fiber context\n");
        abort();
    }
    _nova_test_park_door(NOVA_TEST_PARK_DOOR_BEFORE_MARK, scope, slot, co);
    _nova_park_mark_slot(scope, slot, co);
    nova_gopark(NULL, NULL, NULL, NULL);
    _nova_park_clear_slot(scope, slot);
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
    if (!scope || slot < 0 || slot >= __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE)) {
        /* Plan 221.1 №162: same situation as nova_sched_park above — see its
         * comment for the full explanation (self-slot vs stale scope/slot). */
        fprintf(stderr,
            "nova: blocking operation attempted with no reserved fiber-slot "
            "in this scope (scope=%p count=%d slot=%d) -- a scope only has "
            "slots for its self-registered body (nova_scope_alloc_body_self_slot) "
            "and for spawn'd children; this pair is neither, which means the "
            "TLS (_nova_active_scope,_nova_active_slot) is stale for the "
            "scope actually being blocked in. See Plan 221.1 #162 / "
            "spec/decisions/06-concurrency.md.\n",
            (void*)scope, scope ? __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE) : -1, slot);
        abort();
    }
    mco_coro* co = mco_running();
    if (!co) {
        fprintf(stderr, "nova: nova_sched_park_with_unlock: not in fiber context\n");
        abort();
    }
    /* Mark the slot (parked[] + parked_co[]) WHILE the resource lock is still
     * held by the caller (gopark releases it only post-yield). A racing waker
     * thus observes parked_co before it can reach us via the unlocked resource. */
    _nova_test_park_door(NOVA_TEST_PARK_DOOR_BEFORE_MARK, scope, slot, co);
    _nova_park_mark_slot(scope, slot, co);
    nova_gopark(unlock_fn, unlock_arg, ready, ready_ctx);
    _nova_park_clear_slot(scope, slot);
}

static inline void nova_sched_park_with_unlock(NovaFiberQueue* scope, int slot,
                                                 void (*unlock_fn)(void*),
                                                 void* unlock_arg) {
    nova_sched_park_with_unlock_or_ready(scope, slot, unlock_fn, unlock_arg, NULL, NULL);
}

/* Wake parked fiber. Idempotent. Безопасно вызывать из libuv-callback'а.
 *
 * Plan 44.5 Layer 5 park/wake: если scope->dispatch_ready != NULL (M:N
 * worker scope), вызывает его чтобы re-queue fiber в worker deque.
 * Single-thread: dispatch_ready == NULL — main loop resume'ит fiber сам.
 *
 * Plan 83.4.5.7 (2026-05-23): atomic CAS guard PARKED→IDLE. Только
 * winner вызывает dispatch_ready. Защищает от double-wake → double-push →
 * double-resume race. Без guard'а:
 *   T1: close_cb fires → nova_sched_wake → parked[slot]=false → push.
 *   T2: cancel_wake_all reads stale parked[slot]=true → wake → push AGAIN.
 *   Worker pops twice → concurrent mco_resume → fiber arena slot
 *   corruption (Windows TIB swap conflict / POSIX context double-swap).
 *
 * Bootstrap (single-thread): без atomic тоже работает (один thread). CAS
 * стоит ~10ns — приемлемо для wake hot path. */
static inline void nova_sched_wake(NovaFiberQueue* scope, int slot) {
    if (!scope || slot < 0 || slot >= __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE)) return;
    NovaSchedState* st = nova_sched_find_state(scope);
    if (!st || slot >= nova_sched_cap_acq(st)) return;
    /* Resolve the GENUINELY-parked co via parked_co[slot] (set at gopark, by
     * mco_running) — NOT scope->fibers[slot], which may be NULL'd-but-alive
     * (alloc_slot skip-stale) or reused (review correction #1). Funnel through
     * nova_goready, the by-co single-winner. */
    mco_coro** pco = nova_sched_parked_co_at(st, slot);
    mco_coro* co = pco ? __atomic_load_n(pco, __ATOMIC_ACQUIRE) : NULL;
    if (co) nova_goready(co);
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
 * состояние с RELEASE-ordering ДО `nova_sched_wake`. Park-instance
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
    if (!pred) {                         /* legacy single-shot — как было */
        nova_sched_park(scope, slot);
        return;
    }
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
         * Порядок Деккера: mark_slot публикует parked (SEQ_CST = XCHG, полный
         * барьер на x86) → перепроверка предиката читает опубликованное
         * паблишером (его сторона: SC-store состояния → load parked_co).
         * Хотя бы одна из сторон видит другую; потерять пробуждение стало
         * некому. Если предикат истинен после публикации — слот снимается и
         * возврат БЕЗ gopark: до G1 никакой goready не мог перевести нас в
         * DISPATCHED (R2 требует WAIT), максимум — латч NIL→READY, который
         * следующая парковка с предикатом может поглотить как spurious. */
        mco_coro* _co656 = mco_running();
        if (!_co656) {
            nova_sched_park(scope, slot); /* его же честный abort не-fiber */
            return;
        }
        if (!scope || slot < 0 || slot >= __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE)) {
            nova_sched_park(scope, slot); /* его же честный abort границ */
            return;
        }
        _nova_test_park_door(NOVA_TEST_PARK_DOOR_BEFORE_MARK, scope, slot, _co656);
        _nova_park_mark_slot(scope, slot, _co656);
        if (pred(ctx)) {
            _nova_park_clear_slot(scope, slot);
            return;
        }
        nova_gopark(NULL, NULL, pred, ctx);
        _nova_park_clear_slot(scope, slot);
        if (pred(ctx)) return;           /* predicate satisfied */
        /* spurious wake → re-park */
    }
}

/* №656 (б): wake по слоту С ПРОВЕРКОЙ ТОЖДЕСТВА. Для паблишера, который
 * ЗНАЕТ своего адресата (close_cb держит st->expected_co), но не смеет
 * будить слот вслепую: parked_co[slot] может нести устаревший указатель
 * ЧУЖОГО файбера (clear_slot чистит только флаг), и слепой goready по нему —
 * UAF на пуленом ctx. Тождество с ожидаемым co доказывает: это НАШ файбер,
 * его публикация состоялась, goready безопасен (для close_cb сна адресат
 * доказуемо жив: файбер не покидает sleep до CLOSED, а второго close_cb на
 * один st не бывает). Несовпадение/NULL — безвредный no-op: адресат ещё не
 * опубликовался, и его post-mark перепроверка предиката (см. park_until
 * выше) увидит состояние сама. */
static inline void nova_sched_wake_expected(NovaFiberQueue* scope, int slot,
                                             mco_coro* expected) {
    if (!scope || !expected || slot < 0 || slot >= __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE)) return;
    NovaSchedState* st = nova_sched_find_state(scope);
    if (!st || slot >= nova_sched_cap_acq(st)) return;
    mco_coro** pco = nova_sched_parked_co_at(st, slot);
    mco_coro* co = pco ? __atomic_load_n(pco, __ATOMIC_SEQ_CST) : NULL;
    if (co == expected) nova_goready(expected);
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
static inline void nova_sched_note_set(void) {
    int* note = _nova_interrupt_note_slot();
    if (note) *note = 1;
}

static inline void nova_sched_wait_interrupt_note(NovaFiberQueue* scope, int slot,
                                                  int mark) {
    if (!nova_sched_wait_interrupted(scope, slot, mark)) return;
    nova_sched_note_set();
}

/* Takes the note of the fiber that runs now: 1 when there was one. */
static inline int nova_sched_note_take(void) {
    int* note = _nova_interrupt_note_slot();
    if (!note || !*note) return 0;
    *note = 0;
    return 1;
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
         * skipped). Stale parked[]/parked_co[] would make the NEXT wait on this slot
         * (same fiber's next chained blocking/sleep, or another fiber after slot
         * reuse) cancel-reachable for a wait that already completed. The fiber is
         * already running past its park, so dropping a concurrent wake is correct.
         * The descriptor latch (_nova_park_state) is reset to NIL inside gopark's
         * normal return; nothing slot-indexed remains for it to strand. */
        {
            bool exp_t = true;
            __atomic_compare_exchange_n(
                (volatile bool*)nova_sched_parked_at(st, slot), &exp_t, false,
                false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE);
            mco_coro** pco = nova_sched_parked_co_at(st, slot);
            if (pco) __atomic_store_n(pco, (mco_coro*)NULL, __ATOMIC_RELEASE);
        }
    }
}

/* ─── Cancel wake-all (Plan 83.4.5.1, 2026-05-23) ─────────────────────
 *
 * Walks scope's slots; для каждого parked fiber'а вызывает
 * `nova_sched_wake` который clears parked-flag + (если scope под M:N)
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
 * Idempotent: parked[slot]==false на момент входа → no-op для этого slot'а.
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
        /* Idempotent: parked[slot]==false → wake — no-op (clears flag
         * commit, dispatch_ready возможно re-push'ит running fiber'а
         * в deque, но Chase-Lev push owner-thread'ом — safe). nova_sched_wake
         * проверяет mco_status != MCO_DEAD ДО dispatch — terminated fibers
         * skip'нутся.
         *
         * Под bootstrap (scope->dispatch_ready == NULL) — pure flag-clear.
         * Под M:N (dispatch_ready != NULL) — push в worker deque. */
        if (nova_sched_parked_load(st, i)) {
            nova_sched_wake(scope, i);
        }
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
                 * не-re-popped → drain hang. nova_sched_wake чистит флаг +
                 * dispatch'ит. */
                nova_sched_wake(scope, i);
            }
            /* ASYNC: НЕ unpark'аем — backend сделает wake через close_cb
             * (для sleep) либо waitlist-removal callback (для channels). */
        } else if (nova_sched_parked_load(st, i)) {
            /* Park без registered stop_cb (bare park) — unpark
             * unconditional + dispatch_ready. */
            nova_sched_wake(scope, i);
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
 * that the target op's own predicate re-check absorbs — nova_sched_wake's
 * own pco==NULL guard). Does NOT touch `scope->cancel_requested` — the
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
            nova_sched_wake(scope, slot);
        }
        /* ASYNC: backend (close_cb / waitlist-removal) wakes later, as usual. */
    } else if (nova_sched_parked_load(st, slot)) {
        /* Bare park (no registered stop_cb) — unpark unconditional. */
        nova_sched_wake(scope, slot);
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
         * parked[i]==true && park_state==DISPATCHED (goready won, re-queue in
         * flight) is "alive, not parked" — counting it as parked over-reports.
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
