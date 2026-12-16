/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * first_run_once_shim.h — Registry 221.1 №2376 (diagnostic №656) probe shim.
 *
 * Header-only, like plan143_2/p143_ffi_shim.h. It reads the two diagnostic
 * counters and runs two coroutines of its own, off every worker queue: one
 * whose storage is handed out twice, and one whose context takes the
 * driver's displacement sentinel between two of its resumes. The compiler
 * emits `nova_fn_<name>`, so every function here carries that prefix and
 * uses Nova C ABI types.
 */
#ifndef FIRST_RUN_ONCE_SHIM_H
#define FIRST_RUN_ONCE_SHIM_H

#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include "nova_rt/nova_rt.h"
#include "nova_rt/diag656.h"
#include "nova_rt/fibers.h"

/* The dispatch counter of the diagnostic. runtime.c defines it; no header
 * of the runtime declares it, so the declaration the probe calls through
 * is here, with the definition's own signature. */
void nova_diag656_count_spawn(void);

/* The helper makes the two loads, in two statements, first_run then
 * spawn_dispatched. Each wrapper hands back one of them. */
static inline nova_int nova_fn_first_run_once_first_run(void) {
    long long first_run = 0;
    long long spawn_dispatched = 0;
    nova_diag656_read(&first_run, &spawn_dispatched);
    return (nova_int)first_run;
}

static inline nova_int nova_fn_first_run_once_spawn_dispatched(void) {
    long long first_run = 0;
    long long spawn_dispatched = 0;
    nova_diag656_read(&first_run, &spawn_dispatched);
    return (nova_int)spawn_dispatched;
}

#define FIRST_RUN_ONCE_STACK 32768

/* One block, sized by the descriptor itself. mco_desc_init fills in
 * coro_size (struct + stack + storage) and the runtime's own allocator
 * pair; the block is taken from that pair, kept, and handed out again to
 * every coroutine created from this descriptor. The caller frees it with
 * the matching dealloc once both coroutines are destroyed. */
static void* first_run_once_block = NULL;
static size_t first_run_once_block_size = 0;
static void* first_run_once_block_alloc(size_t size, void* data) {
    (void)data;
    return (first_run_once_block && size <= first_run_once_block_size) ? first_run_once_block : NULL;
}
static void first_run_once_block_dealloc(void* ptr, size_t size, void* data) {
    (void)ptr; (void)size; (void)data;
}
static void first_run_once_noop(mco_coro* co) { (void)co; }

/* 1: the second coroutine got the first one's storage and its mark was
 * clear, both destroyed, the block freed. 0: anything else. */
static inline nova_int nova_fn_first_run_once_reuse(void) {
    mco_desc desc = mco_desc_init(first_run_once_noop, FIRST_RUN_ONCE_STACK);
    void* (*saved_alloc)(size_t, void*) = desc.alloc_cb;
    void (*saved_dealloc)(void*, size_t, void*) = desc.dealloc_cb;
    void* saved_data = desc.allocator_data;
    if (!saved_alloc || !saved_dealloc || desc.coro_size == 0) return 0;
    first_run_once_block = saved_alloc(desc.coro_size, saved_data);
    first_run_once_block_size = desc.coro_size;
    if (!first_run_once_block) return 0;
    desc.alloc_cb = first_run_once_block_alloc;
    desc.dealloc_cb = first_run_once_block_dealloc;
    mco_coro* first = NULL;
    mco_coro* second = NULL;
    nova_int result = 0;
    if (mco_create(&first, &desc) == MCO_SUCCESS && first == first_run_once_block) {
        first->nova_first_run_pending = 1;
        if (mco_destroy(first) == MCO_SUCCESS
            && mco_create(&second, &desc) == MCO_SUCCESS && second == first) {
            result = second->nova_first_run_pending == 0 ? 1 : 0;
            if (mco_destroy(second) != MCO_SUCCESS) result = 0;
        }
    }
    saved_dealloc(first_run_once_block, desc.coro_size, saved_data);
    first_run_once_block = NULL;
    first_run_once_block_size = 0;
    return result;
}

/* A coroutine no spawn dispatched. It is given the mark a scoped dispatch
 * would leave and one dispatched count, then resumed through the runtime's
 * own resume gate, on this thread, with no queue involved. The body yields
 * three times and is entered four times. After the first resume its context
 * takes the -2 sentinel the driver writes for a displaced fiber; that is
 * the whole of the imitation -- it is not the driver's stale-slot race, and
 * no scope table is touched. The body records the slot it sees on each
 * entry, so the caller can tell that the sentinel was really there at the
 * gate of every later resume. */
static int first_run_once_seen_slots[4];
static int first_run_once_seen_count = 0;
static int first_run_once_yield_failed = 0;
static void first_run_once_yield_entry(mco_coro* co) {
    NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);
    for (int i = 0; i < 4; i++) {
        if (base && first_run_once_seen_count < 4) {
            first_run_once_seen_slots[first_run_once_seen_count++] = base->_nova_worker_slot;
        }
        /* The fourth entry only records: the body ends here. */
        if (i < 3 && mco_yield(co) != MCO_SUCCESS) first_run_once_yield_failed = 1;
    }
}
static long long first_run_once_displaced_spawn_delta = -1;
static long long first_run_once_displaced_first_delta = -1;
/* 1: the fourth resume was owned and ended the body, the three before it
 * were owned and did not end it. 0: otherwise. */
static nova_int first_run_once_displaced_shape = 0;

/* An outcome the resume gate's contract does not allow here -- not owned,
 * or a body that is neither running on nor finished -- cannot be unwound
 * without touching a coroutine this probe may not touch. It ends the test
 * process; there is nothing to clean up that matters. */
static void first_run_once_unexpected(void) {
    fprintf(stderr, "first_run_once: unexpected resume outcome in the isolated probe\n");
    fflush(stderr);
    abort();
}

static inline void nova_fn_first_run_once_displaced_controlled(void) {
    first_run_once_seen_count = 0;
    first_run_once_yield_failed = 0;
    first_run_once_displaced_spawn_delta = -1;
    first_run_once_displaced_first_delta = -1;
    first_run_once_displaced_shape = 0;
    NovaSpawnCtxBase base;
    memset(&base, 0, sizeof(base));
    base._nova_worker_slot = 3;  /* a real-looking slot for the first resume */
    mco_desc desc = mco_desc_init(first_run_once_yield_entry, FIRST_RUN_ONCE_STACK);
    void* (*saved_alloc)(size_t, void*) = desc.alloc_cb;
    void (*saved_dealloc)(void*, size_t, void*) = desc.dealloc_cb;
    void* saved_data = desc.allocator_data;
    if (!saved_alloc || !saved_dealloc || desc.coro_size == 0) first_run_once_unexpected();
    first_run_once_block = saved_alloc(desc.coro_size, saved_data);
    first_run_once_block_size = desc.coro_size;
    if (!first_run_once_block) first_run_once_unexpected();
    desc.alloc_cb = first_run_once_block_alloc;
    desc.dealloc_cb = first_run_once_block_dealloc;
    desc.user_data = &base;
    mco_coro* co = NULL;
    if (mco_create(&co, &desc) != MCO_SUCCESS || co != first_run_once_block) {
        saved_dealloc(first_run_once_block, desc.coro_size, saved_data);
        first_run_once_block = NULL;
        first_run_once_displaced_spawn_delta = 0;
        first_run_once_displaced_first_delta = 0;
        return;
    }
    co->nova_first_run_pending = 1;
    long long first_run_before = 0;
    long long spawn_before = 0;
    nova_diag656_read(&first_run_before, &spawn_before);
    nova_diag656_count_spawn();

    /* Resume 1: the first start. */
    NovaResumeOutcome out = nova_resume_fiber(co, &base, NULL, NULL);
    if (!out.owned || out.dead || out.parked) first_run_once_unexpected();
    nova_fiber_state_store(co, NOVA_FIBER_STATE_IDLE);
    /* The sentinel, between resume 1 and resume 2. */
    base._nova_worker_slot = -2;
    for (int i = 0; i < 2; i++) {
        out = nova_resume_fiber(co, &base, NULL, NULL);
        if (!out.owned || out.dead || out.parked) first_run_once_unexpected();
        nova_fiber_state_store(co, NOVA_FIBER_STATE_IDLE);
    }
    /* Resume 4: the body records once more and ends. */
    out = nova_resume_fiber(co, &base, NULL, NULL);
    /* `parked` is defined for a live fiber only: not looked at here. */
    if (!out.owned || !out.dead) first_run_once_unexpected();
    first_run_once_displaced_shape = 1;
    nova_fiber_state_store(co, NOVA_FIBER_STATE_DEAD);
    if (mco_destroy(co) != MCO_SUCCESS) first_run_once_unexpected();
    saved_dealloc(first_run_once_block, desc.coro_size, saved_data);
    first_run_once_block = NULL;
    first_run_once_block_size = 0;
    long long first_run_after = 0;
    long long spawn_after = 0;
    nova_diag656_read(&first_run_after, &spawn_after);
    first_run_once_displaced_spawn_delta = spawn_after - spawn_before;
    first_run_once_displaced_first_delta = first_run_after - first_run_before;
}
static inline nova_int nova_fn_first_run_once_displaced_spawn(void) {
    return (nova_int)first_run_once_displaced_spawn_delta;
}
static inline nova_int nova_fn_first_run_once_displaced_first(void) {
    return (nova_int)first_run_once_displaced_first_delta;
}
/* 7: four entries saw the slots 3, -2, -2, -2 and every yield succeeded. */
static inline nova_int nova_fn_first_run_once_displaced_slots(void) {
    if (first_run_once_seen_count != 4 || first_run_once_yield_failed) return 0;
    return (first_run_once_seen_slots[0] == 3
            && first_run_once_seen_slots[1] == -2
            && first_run_once_seen_slots[2] == -2
            && first_run_once_seen_slots[3] == -2) ? 7 : 0;
}
static inline nova_int nova_fn_first_run_once_displaced_shape_ok(void) {
    return (nova_int)first_run_once_displaced_shape;
}

#endif
