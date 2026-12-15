/* io_wait.h — the outcome of one I/O wait, and cancel as a flag.
 *
 * Wait rules В5 and В6 (docs/dev/mn-coding-conventions.md §16), shared by the
 * libuv substrates net.c, fs.c and process.c.
 *
 * Rule В5 — cancel is a flag, not an action. A stop callback (the cancel walk
 * of a scope, or the deadline of a `supervised` block that owns the waiter's
 * slot) publishes CANCELLED and returns NOVA_STOP_SYNC; that is all it does.
 * The walk readies the parked fiber, and the OWNER applies the cancel in its
 * own one site, after its wake: it closes, kills or uv_cancel's, and leaves.
 * No callback that runs on the canceller's thread touches a handle or frees
 * a request, so a cancel cannot race the owner's post-wake reads.
 *
 * Rule В6 — one word, one outcome. The completion callback and the cancel
 * publish into the SAME word by a read-modify-write, and the
 * read-modify-writes of one word are totally ordered. The value each side
 * read back tells it whether the other side was first:
 *   - the callback found CANCELLED: the cancel was first, it loses;
 *   - the cancel found READY: readiness was first, the result is returned.
 * There is no interleaving in which both sides believe they won, and none in
 * which a late completion turns an already observed cancel into a result.
 *
 * The pair `done` + `cancelled` cannot give that: a callback that lands after
 * the cancel flag is set reads as "done" just the same as one that landed
 * before it. */
#ifndef NOVA_RT_IO_WAIT_H
#define NOVA_RT_IO_WAIT_H

#include <stdint.h>

#define NOVA_IO_READY       1   /* the completion published its result */
#define NOVA_IO_CANCELLED   2   /* a cancel was published (rule В5) */
#define NOVA_IO_READY_FIRST 4   /* the cancel itself saw READY: readiness won */

typedef struct {
    nova_atomic_int word;
} NovaIoOutcome;

static inline void nova_io_outcome_init(NovaIoOutcome* o) {
    nova_aint_init(&o->word, 0);
}

/* Side of the completion callback. Returns 1 when readiness is the outcome. */
static inline int nova_io_publish_ready(NovaIoOutcome* o) {
    int32_t prev = __atomic_fetch_or((volatile int32_t*)&o->word, NOVA_IO_READY,
                                     __ATOMIC_SEQ_CST);
    return (prev & NOVA_IO_CANCELLED) == 0;
}

/* Side of the stop callback: the flag, and the record of which side was
 * first. The only write a canceller makes.
 *
 * A wait may be cancelled more than once (the cancel walk of its scope,
 * the deadline timer of its block, the pre-cancel latch of its
 * registration): the first of those decided the order, and a later one
 * finds its own bit already there. It must not read the READY of a
 * completion that lost as one that came first. */
static inline void nova_io_publish_cancel(NovaIoOutcome* o) {
    /* One CAS publishes both flags when READY wins. The callback has
     * already transferred its result to the waiter, so a separate CANCELLED
     * store would let the waiter discard that result (r2322_io_outcome.c). */
    int32_t prev = __atomic_load_n(&o->word, __ATOMIC_SEQ_CST);
    while (!(prev & NOVA_IO_CANCELLED)) {
        int32_t next = prev | NOVA_IO_CANCELLED;
        if (prev & NOVA_IO_READY) next |= NOVA_IO_READY_FIRST;
        if (__atomic_compare_exchange_n(&o->word, &prev, next, 0,
                                         __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST)) return;
    }
}

/* The park predicate: the wait ends on whichever side published. */
static inline nova_bool nova_io_settled(NovaIoOutcome* o) {
    return (__atomic_load_n((volatile int32_t*)&o->word, __ATOMIC_ACQUIRE) & 3) != 0;
}

/* Whether the completion callback has landed -- with or against the cancel. */
static inline nova_bool nova_io_ready(NovaIoOutcome* o) {
    return (__atomic_load_n((volatile int32_t*)&o->word, __ATOMIC_ACQUIRE)
            & NOVA_IO_READY) != 0;
}

/* The owner's verdict, read after its wake: 1 when the result is the
 * outcome (readiness, first or unopposed), 0 when the wait is not ready or
 * the cancel was first. */
static inline int nova_io_ready_won(NovaIoOutcome* o) {
    int32_t w = __atomic_load_n((volatile int32_t*)&o->word, __ATOMIC_ACQUIRE);
    if (w & NOVA_IO_READY_FIRST) return 1;
    if (w & NOVA_IO_CANCELLED) return 0;
    return (w & NOVA_IO_READY) != 0;
}

static inline nova_bool nova_io_cancelled(NovaIoOutcome* o) {
    return (__atomic_load_n((volatile int32_t*)&o->word, __ATOMIC_ACQUIRE)
            & NOVA_IO_CANCELLED) != 0;
}

#endif /* NOVA_RT_IO_WAIT_H */
