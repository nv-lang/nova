/* SPDX-License-Identifier: MIT OR Apache-2.0
 *
 * p2577_shim.h — No. 2577 (D493, resource-scoped Exclusive) fixture shim.
 *
 * A small pool of handles with a trusted access contract, written in ISO C
 * plus one compare-and-swap so every toolchain of the corpus builds it.
 * A handle is the number of its slot; the slot carries no data.
 *
 *   p2577_acquire()  -> a new handle, 1..P2577_POOL; 0 when the pool is full
 *   p2577_release(h) -> 0 when `h` was a live handle and is now released,
 *                       -1 for a handle that is not live
 *
 * Both directions are one compare-and-swap on the slot (0 -> 1 to hand out,
 * 1 -> 0 to take back). Only a successful hand-out makes a handle live and
 * only a successful take-back ends it, so two fibers on two OS threads never
 * hold the same handle, and a repeated release is refused.
 *
 * Nova `int` is `nova_int` (pointer-sized); a handle is that integer, so the
 * signatures carry no pointer and no width conversion.
 */
#ifndef P2577_SHIM_H
#define P2577_SHIM_H

#include "nova_rt/nova_rt.h"

#define P2577_POOL 8

/* 0 = free, 1 = live. Every read and write goes through p2577_swap. */
static long p2577_live[P2577_POOL];

/* One compare-and-swap: stores `desired` when the slot holds `expected`.
 * Answers the value the slot held. */
static long p2577_swap(long *slot, long expected, long desired) {
#if defined(_WIN32)
    return (long)InterlockedCompareExchange((volatile LONG *)slot, (LONG)desired, (LONG)expected);
#elif defined(__GNUC__) || defined(__clang__)
    long seen = expected;
    __atomic_compare_exchange_n(slot, &seen, desired, 0,
                                __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST);
    return seen;
#else
#error "p2577_shim.h: no compare-and-swap for this toolchain"
#endif
}

static inline nova_int p2577_acquire(void) {
    for (nova_int i = 0; i < P2577_POOL; ++i) {
        if (p2577_swap(&p2577_live[i], 0, 1) == 0) {
            return i + 1;
        }
    }
    return 0;
}

static inline nova_int p2577_release(nova_int h) {
    if (h < 1 || h > P2577_POOL) {
        return -1;
    }
    return p2577_swap(&p2577_live[h - 1], 1, 0) == 1 ? 0 : -1;
}

#endif /* P2577_SHIM_H */
