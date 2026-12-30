// SPDX-License-Identifier: MIT OR Apache-2.0
#ifndef NOVA_RT_SYNC_PRIMITIVES_H
#define NOVA_RT_SYNC_PRIMITIVES_H

#include <stdio.h>
#include <stdlib.h>
#include <time.h>      /* nanosleep — the wake-walk test door's hold (fixtures only) */
#include "timer_start.h"

#ifdef __cplusplus
extern "C" {
#endif

/* Plan 18 std.sync: fiber-aware AtomicInt / AtomicBool / Mutex / WaitGroup / Once.
 *
 * Included from nova_rt.h AFTER nova_sched.h (needs nova_sched_park_with_unlock,
 * nova_goready) and fibers.h (_nova_active_scope, _nova_active_slot TLS).
 *
 * Eight rules of waiting (docs/dev/mn-coding-conventions.md §16): every
 * wake of this file is BY POINTER to the parked fiber, read under the
 * primitive's lock next to the unlink of the waiter's record (rule В2);
 * no wait of this file spins without a bound -- a fiber parks at once, an
 * OS thread sleeps in the kernel after a bounded number of attempts
 * (rule В4); every wait has one outcome word written by the side that
 * unlinks the record, under the primitive's lock (rule В6). The wait node
 * (NovaWaitNode, below) is where the three are kept.
 *
 * Design:
 *  - AtomicInt / AtomicBool: thin wrappers around __atomic_* builtins. No park/wake.
 *  - Mutex: nova_park_mutex_t guards `locked` + waiter list. Fiber waiters park;
 *    an OS-thread waiter sleeps on its node's word.
 *  - WaitGroup: nova_park_mutex_t guards `count` + waiter list. wait() parks when
 *    count > 0; done() wakes all waiters when count reaches 0.
 *  - Once: state machine NEW→RUNNING→DONE. First caller transitions NEW→RUNNING
 *    and returns true (should do the work). Concurrent callers park until DONE.
 *    All callers other than the first return false only after DONE is set.
 *
 * Waiter structs are stack-allocated in the parking fiber's call frame —
 * identical to ChannelWaiter pattern in channels.h. Safe because the fiber
 * stack is fixed (8 MB) and persists until the fiber resumes.
 *
 * Non-fiber path (_nova_active_slot < 0): the caller queues the same waiter
 * record and sleeps on its node (NovaThreadWait) until the waker unlinks
 * the record. This covers init/teardown and test scenarios that call sync
 * primitives outside a supervised scope.
 *
 * INVARIANTS (checked via NOVA_SYNC_ASSERT in debug builds):
 *  - Mutex.unlock() must be called only when the mutex is locked.
 *  - WaitGroup.done() must not decrement below zero.
 *  - Once.done() must be called exactly once, by the fiber whose run() returned true.
 *
 * NOT SUPPORTED (by design, same as Go/parking_lot):
 *  - Mutex is NOT reentrant. Calling lock() twice from the same fiber deadlocks.
 *  - WaitGroup.add() after wait() has started is undefined (same as Go).
 */

/* ── Debug assertions ──────────────────────────────────────────── */

#ifdef NOVA_DEBUG
#  define NOVA_SYNC_ASSERT(cond, msg)                                   \
     do {                                                                \
         if (!(cond)) {                                                  \
             fprintf(stderr, "[nova sync] FATAL: " msg "\n");           \
             abort();                                                    \
         }                                                               \
     } while (0)
#else
#  define NOVA_SYNC_ASSERT(cond, msg) ((void)0)
#endif

/* ── CPU yield hint ────────────────────────────────────────────── */

/* Used in OS-thread spin loops. Reduces bus traffic and gives the OS
 * scheduler a hint that this thread is busy-waiting.
 * x86: PAUSE reduces pipeline pressure (1 instruction vs tight CAS loop).
 * ARM: YIELD is the equivalent hint.
 * Windows: YieldProcessor() wraps the PAUSE/YIELD intrinsic. */
/* _nova_cpu_yield moved to sync.h (shared with nova_park_mutex_t); the
 * guard keeps this definition for any include order that reaches this
 * header without sync.h's. */
#ifndef NOVA_CPU_YIELD_DEFINED
#define NOVA_CPU_YIELD_DEFINED
static inline void _nova_cpu_yield(void) {
#if defined(_WIN32)
    YieldProcessor();
#elif defined(__aarch64__) || defined(__arm64__)
    __asm__ volatile("yield" ::: "memory");
#elif defined(__x86_64__) || defined(__i386__)
    __asm__ volatile("pause" ::: "memory");
#endif
    /* On other POSIX platforms: fall through — the nova_mutex_lock/unlock
     * pair in the spin loop already implies OS scheduler interaction. */
}
#endif

/* ── Plan 103.9 (D174): Guard struct definitions ────────────────────────
 * These structs are FULLY DEFINED here (before the lock/read/write/acquire
 * functions that allocate them) so that sizeof(Nova_MutexGuard) etc. are
 * valid at allocation sites. The Nova types (type MutexGuard consume { ptr int })
 * are listed in RUNTIME_DEFINED_TYPES so codegen does not re-emit them.
 *
 * Guard structs hold a single nova_int ptr — an opaque pointer cast to int64_t.
 * Consume methods cast back via (Nova_Mutex*)(uintptr_t)(uint64_t)g->ptr.
 *
 * C mangling (Plan 100.6 D164):
 *   consume method → Nova_{T}_consume_{name}
 *   regular method → Nova_{T}_method_{name}
 */
struct Nova_MutexGuard_s  { nova_int ptr; };  typedef struct Nova_MutexGuard_s Nova_MutexGuard;
struct Nova_ReadGuard_s   { nova_int ptr; };  typedef struct Nova_ReadGuard_s  Nova_ReadGuard;
struct Nova_WriteGuard_s  { nova_int ptr; };  typedef struct Nova_WriteGuard_s Nova_WriteGuard;
struct Nova_Permit_s      { nova_int ptr; };  typedef struct Nova_Permit_s     Nova_Permit;
struct Nova_OnceGuard_s   { nova_int ptr; };  typedef struct Nova_OnceGuard_s  Nova_OnceGuard;
/* ── End Plan 103.9 guard struct definitions ──────────────────────────── */

/* ── Plan 207 [M-cas-return-witnessed-value]: CAS-witness raw structs ────
 *
 * `compare_exchange`/`compare_exchange_weak` return `Result[(), T]` at the
 * Nova level (Ok(()) success / Err(actual) failure, `actual` = witnessed
 * value read by the C11 atomic op on failure — no second load() needed).
 *
 * C11 `__atomic_compare_exchange_n(obj, &expected, desired, weak, ...)`
 * already writes the observed current value into `expected` on failure
 * (and leaves it unchanged — i.e. equal to the input — on success). The
 * private `@cmpxchg` intrinsic below captures that value unconditionally
 * and returns it alongside the success flag as one of these small value
 * structs; the PUBLIC `compare_exchange`/`_weak` wrapper is a plain (non-
 * extern) `.nv` fn that builds `Ok(())`/`Err(witness)` from it via ordinary
 * Result codegen (no hand-written Result construction here).
 *
 * `type CasRaw*(ok bool, witness T)` (named tuple, D215) are declared in
 * sync.nv for the type-checker only — these C structs are the actual
 * definition (RUNTIME_DEFINED_TYPES in emit_c.rs skips re-emission, same
 * convention as the Plan 103.9 guard structs above / MemOrdering below).
 */
typedef struct { nova_bool ok; int64_t  witness; } NovaTuple_CasRawI64;
typedef struct { nova_bool ok; int32_t  witness; } NovaTuple_CasRawI32;
typedef struct { nova_bool ok; int16_t  witness; } NovaTuple_CasRawI16;
typedef struct { nova_bool ok; int8_t   witness; } NovaTuple_CasRawI8;
typedef struct { nova_bool ok; uint64_t witness; } NovaTuple_CasRawU64;
typedef struct { nova_bool ok; uint32_t witness; } NovaTuple_CasRawU32;
typedef struct { nova_bool ok; uint16_t witness; } NovaTuple_CasRawU16;
typedef struct { nova_bool ok; nova_byte witness; } NovaTuple_CasRawU8;
typedef struct { nova_bool ok; nova_int witness; } NovaTuple_CasRawInt;
typedef struct { nova_bool ok; nova_uint witness; } NovaTuple_CasRawUint;
typedef struct { nova_bool ok; nova_bool witness; } NovaTuple_CasRawBool;
/* ── End Plan 207 CAS-witness raw structs ─────────────────────────────── */

/* ── MemOrdering (Plan 103.1, relocated forward for Plan 103.2) ───────
 *
 * Pre-declared here so nova_mo_c() and all sized-atomic ordering-aware
 * methods can reference Nova_MemOrdering* — they appear in the file
 * before the Once/fence section where this was originally defined.
 * Codegen skips re-emitting MemOrdering (RUNTIME_DEFINED_TYPES in emit_c.rs).
 * Tag values = D167: Relaxed=0 Acquire=1 Release=2 AcqRel=3 SeqCst=4.
 */
typedef enum {
    NOVA_TAG_MemOrdering_Relaxed = 0,
    NOVA_TAG_MemOrdering_Acquire = 1,
    NOVA_TAG_MemOrdering_Release = 2,
    NOVA_TAG_MemOrdering_AcqRel  = 3,
    NOVA_TAG_MemOrdering_SeqCst  = 4,
} Nova_MemOrdering_Tag;

typedef struct Nova_MemOrdering Nova_MemOrdering;
struct Nova_MemOrdering {
    Nova_MemOrdering_Tag tag;
    union { char _dummy; } payload;   /* unit-only variants — MSVC requires >=1 member */
};

/* Constructors — normally emitted by emit_sum_type; here because MemOrdering
 * is in RUNTIME_DEFINED_TYPES (emit_sum_type is skipped). */
static inline Nova_MemOrdering* nova_make_MemOrdering_Relaxed(void) {
    Nova_MemOrdering* _r = (Nova_MemOrdering*)nova_alloc(sizeof(Nova_MemOrdering));
    _r->tag = NOVA_TAG_MemOrdering_Relaxed;
    return _r;
}
static inline Nova_MemOrdering* nova_make_MemOrdering_Acquire(void) {
    Nova_MemOrdering* _r = (Nova_MemOrdering*)nova_alloc(sizeof(Nova_MemOrdering));
    _r->tag = NOVA_TAG_MemOrdering_Acquire;
    return _r;
}
static inline Nova_MemOrdering* nova_make_MemOrdering_Release(void) {
    Nova_MemOrdering* _r = (Nova_MemOrdering*)nova_alloc(sizeof(Nova_MemOrdering));
    _r->tag = NOVA_TAG_MemOrdering_Release;
    return _r;
}
static inline Nova_MemOrdering* nova_make_MemOrdering_AcqRel(void) {
    Nova_MemOrdering* _r = (Nova_MemOrdering*)nova_alloc(sizeof(Nova_MemOrdering));
    _r->tag = NOVA_TAG_MemOrdering_AcqRel;
    return _r;
}
static inline Nova_MemOrdering* nova_make_MemOrdering_SeqCst(void) {
    Nova_MemOrdering* _r = (Nova_MemOrdering*)nova_alloc(sizeof(Nova_MemOrdering));
    _r->tag = NOVA_TAG_MemOrdering_SeqCst;
    return _r;
}
/* ── Plan 103.2: MemOrdering → __ATOMIC_* helper ───────────────── */

/* Convert Nova_MemOrdering* tag to the corresponding __ATOMIC_* constant.
 * Used by all ordering-aware overloads below. SeqCst is the default.
 * Tag values coordinated with NOVA_TAG_MemOrdering_* above. */
static inline int nova_mo_c(const Nova_MemOrdering* ord) {
    switch (ord->tag) {
        case NOVA_TAG_MemOrdering_Relaxed: return __ATOMIC_RELAXED;
        case NOVA_TAG_MemOrdering_Acquire: return __ATOMIC_ACQUIRE;
        case NOVA_TAG_MemOrdering_Release: return __ATOMIC_RELEASE;
        case NOVA_TAG_MemOrdering_AcqRel:  return __ATOMIC_ACQ_REL;
        case NOVA_TAG_MemOrdering_SeqCst:
        default:                           return __ATOMIC_SEQ_CST;
    }
}

/* ── Plan 103.2: AtomicI64 ─────────────────────────────────────── */

typedef struct { int64_t v; } NovaValue_AtomicI64;

/* Plan 248 (wave 3, D447 #no_copy): value-inside representation — no
 * heap allocation, no pointer indirection. Constructed directly on the
 * caller's stack (or wherever the containing value lives); methods still
 * take NovaValue_AtomicI64* (address of that in-place field), unchanged. */
static inline NovaValue_AtomicI64 Nova_AtomicI64_static_new(nova_int v) {
    NovaValue_AtomicI64 a;
    a.v = (int64_t)v;
    return a;
}
/* load */
static inline nova_int Nova_AtomicI64_method_load_MemOrdering(const NovaValue_AtomicI64* a, const Nova_MemOrdering* ord) {
    return (nova_int)__atomic_load_n(&a->v, nova_mo_c(ord));
}
static inline nova_int Nova_AtomicI64_method_load(const NovaValue_AtomicI64* a) {
    return (nova_int)__atomic_load_n(&a->v, __ATOMIC_SEQ_CST);
}
/* store */
static inline nova_unit Nova_AtomicI64_method_store_MemOrdering(NovaValue_AtomicI64* a, nova_int v, const Nova_MemOrdering* ord) {
    __atomic_store_n(&a->v, (int64_t)v, nova_mo_c(ord)); return NOVA_UNIT;
}
static inline nova_unit Nova_AtomicI64_method_store_i64(NovaValue_AtomicI64* a, nova_int v) {
    __atomic_store_n(&a->v, (int64_t)v, __ATOMIC_SEQ_CST); return NOVA_UNIT;
}
/* swap */
static inline nova_int Nova_AtomicI64_method_swap_MemOrdering(NovaValue_AtomicI64* a, nova_int v, const Nova_MemOrdering* ord) {
    return (nova_int)__atomic_exchange_n(&a->v, (int64_t)v, nova_mo_c(ord));
}
static inline nova_int Nova_AtomicI64_method_swap_i64(NovaValue_AtomicI64* a, nova_int v) {
    return (nova_int)__atomic_exchange_n(&a->v, (int64_t)v, __ATOMIC_SEQ_CST);
}
/* compare_exchange (Plan 207: raw ok+witness, one intrinsic for strong+weak —
 * public compare_exchange/_weak wrappers (plain .nv fn) build Result[(), i64]. */
static inline NovaTuple_CasRawI64 Nova_AtomicI64_method_cmpxchg(
        NovaValue_AtomicI64* a, nova_int expected_val, nova_int desired, nova_bool weak,
        const Nova_MemOrdering* success_ord, const Nova_MemOrdering* failure_ord) {
    int64_t exp = (int64_t)expected_val;
    nova_bool ok = (nova_bool)__atomic_compare_exchange_n(&a->v, &exp, (int64_t)desired,
        weak, nova_mo_c(success_ord), nova_mo_c(failure_ord));
    NovaTuple_CasRawI64 r; r.ok = ok; r.witness = exp; return r;
}
/* fetch_add */
static inline nova_int Nova_AtomicI64_method_fetch_add_MemOrdering(NovaValue_AtomicI64* a, nova_int v, const Nova_MemOrdering* ord) { return (nova_int)__atomic_fetch_add(&a->v, (int64_t)v, nova_mo_c(ord)); }
static inline nova_int Nova_AtomicI64_method_fetch_add_i64(NovaValue_AtomicI64* a, nova_int v) { return (nova_int)__atomic_fetch_add(&a->v, (int64_t)v, __ATOMIC_SEQ_CST); }
/* fetch_sub */
static inline nova_int Nova_AtomicI64_method_fetch_sub_MemOrdering(NovaValue_AtomicI64* a, nova_int v, const Nova_MemOrdering* ord) { return (nova_int)__atomic_fetch_sub(&a->v, (int64_t)v, nova_mo_c(ord)); }
static inline nova_int Nova_AtomicI64_method_fetch_sub_i64(NovaValue_AtomicI64* a, nova_int v) { return (nova_int)__atomic_fetch_sub(&a->v, (int64_t)v, __ATOMIC_SEQ_CST); }
/* fetch_or */
static inline nova_int Nova_AtomicI64_method_fetch_or_MemOrdering(NovaValue_AtomicI64* a, nova_int v, const Nova_MemOrdering* ord) { return (nova_int)__atomic_fetch_or(&a->v, (int64_t)v, nova_mo_c(ord)); }
static inline nova_int Nova_AtomicI64_method_fetch_or_i64(NovaValue_AtomicI64* a, nova_int v) { return (nova_int)__atomic_fetch_or(&a->v, (int64_t)v, __ATOMIC_SEQ_CST); }
/* fetch_and */
static inline nova_int Nova_AtomicI64_method_fetch_and_MemOrdering(NovaValue_AtomicI64* a, nova_int v, const Nova_MemOrdering* ord) { return (nova_int)__atomic_fetch_and(&a->v, (int64_t)v, nova_mo_c(ord)); }
static inline nova_int Nova_AtomicI64_method_fetch_and_i64(NovaValue_AtomicI64* a, nova_int v) { return (nova_int)__atomic_fetch_and(&a->v, (int64_t)v, __ATOMIC_SEQ_CST); }
/* fetch_xor */
static inline nova_int Nova_AtomicI64_method_fetch_xor_MemOrdering(NovaValue_AtomicI64* a, nova_int v, const Nova_MemOrdering* ord) { return (nova_int)__atomic_fetch_xor(&a->v, (int64_t)v, nova_mo_c(ord)); }
static inline nova_int Nova_AtomicI64_method_fetch_xor_i64(NovaValue_AtomicI64* a, nova_int v) { return (nova_int)__atomic_fetch_xor(&a->v, (int64_t)v, __ATOMIC_SEQ_CST); }
/* fetch_max (CAS loop — no __atomic_fetch_max builtin) */
static inline nova_int Nova_AtomicI64_method_fetch_max_MemOrdering(NovaValue_AtomicI64* a, nova_int v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); int64_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur < (int64_t)v) { if (__atomic_compare_exchange_n(&a->v, &cur, (int64_t)v, true, mo, __ATOMIC_RELAXED)) break; }
    return (nova_int)cur;
}
static inline nova_int Nova_AtomicI64_method_fetch_max_i64(NovaValue_AtomicI64* a, nova_int v) {
    int64_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur < (int64_t)v) { if (__atomic_compare_exchange_n(&a->v, &cur, (int64_t)v, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; }
    return (nova_int)cur;
}
/* fetch_min */
static inline nova_int Nova_AtomicI64_method_fetch_min_MemOrdering(NovaValue_AtomicI64* a, nova_int v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); int64_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur > (int64_t)v) { if (__atomic_compare_exchange_n(&a->v, &cur, (int64_t)v, true, mo, __ATOMIC_RELAXED)) break; }
    return (nova_int)cur;
}
static inline nova_int Nova_AtomicI64_method_fetch_min_i64(NovaValue_AtomicI64* a, nova_int v) {
    int64_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur > (int64_t)v) { if (__atomic_compare_exchange_n(&a->v, &cur, (int64_t)v, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; }
    return (nova_int)cur;
}
/* fetch_nand */
static inline nova_int Nova_AtomicI64_method_fetch_nand_MemOrdering(NovaValue_AtomicI64* a, nova_int v, const Nova_MemOrdering* ord) { return (nova_int)__atomic_fetch_nand(&a->v, (int64_t)v, nova_mo_c(ord)); }
static inline nova_int Nova_AtomicI64_method_fetch_nand_i64(NovaValue_AtomicI64* a, nova_int v) { return (nova_int)__atomic_fetch_nand(&a->v, (int64_t)v, __ATOMIC_SEQ_CST); }

/* ── Plan 103.2: AtomicI32 ─────────────────────────────────────── */

typedef struct { int32_t v; } NovaValue_AtomicI32;

/* Plan 248 (wave 3): value-inside — see AtomicI64 comment above. */
static inline NovaValue_AtomicI32 Nova_AtomicI32_static_new(int32_t v) {
    NovaValue_AtomicI32 a; a.v = v; return a;
}
static inline int32_t Nova_AtomicI32_method_load_MemOrdering(const NovaValue_AtomicI32* a, const Nova_MemOrdering* ord) { return __atomic_load_n(&a->v, nova_mo_c(ord)); }
static inline int32_t Nova_AtomicI32_method_load(const NovaValue_AtomicI32* a) { return __atomic_load_n(&a->v, __ATOMIC_SEQ_CST); }
static inline nova_unit Nova_AtomicI32_method_store_MemOrdering(NovaValue_AtomicI32* a, int32_t v, const Nova_MemOrdering* ord) { __atomic_store_n(&a->v, v, nova_mo_c(ord)); return NOVA_UNIT; }
static inline nova_unit Nova_AtomicI32_method_store_i32(NovaValue_AtomicI32* a, int32_t v) { __atomic_store_n(&a->v, v, __ATOMIC_SEQ_CST); return NOVA_UNIT; }
static inline int32_t Nova_AtomicI32_method_swap_MemOrdering(NovaValue_AtomicI32* a, int32_t v, const Nova_MemOrdering* ord) { return __atomic_exchange_n(&a->v, v, nova_mo_c(ord)); }
static inline int32_t Nova_AtomicI32_method_swap_i32(NovaValue_AtomicI32* a, int32_t v) { return __atomic_exchange_n(&a->v, v, __ATOMIC_SEQ_CST); }
static inline NovaTuple_CasRawI32 Nova_AtomicI32_method_cmpxchg(NovaValue_AtomicI32* a, int32_t e, int32_t d, nova_bool weak, const Nova_MemOrdering* s, const Nova_MemOrdering* f) {
    nova_bool ok = (nova_bool)__atomic_compare_exchange_n(&a->v, &e, d, weak, nova_mo_c(s), nova_mo_c(f));
    NovaTuple_CasRawI32 r; r.ok = ok; r.witness = e; return r;
}
static inline int32_t Nova_AtomicI32_method_fetch_add_MemOrdering(NovaValue_AtomicI32* a, int32_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_add(&a->v, v, nova_mo_c(ord)); }
static inline int32_t Nova_AtomicI32_method_fetch_add_i32(NovaValue_AtomicI32* a, int32_t v) { return __atomic_fetch_add(&a->v, v, __ATOMIC_SEQ_CST); }
static inline int32_t Nova_AtomicI32_method_fetch_sub_MemOrdering(NovaValue_AtomicI32* a, int32_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_sub(&a->v, v, nova_mo_c(ord)); }
static inline int32_t Nova_AtomicI32_method_fetch_sub_i32(NovaValue_AtomicI32* a, int32_t v) { return __atomic_fetch_sub(&a->v, v, __ATOMIC_SEQ_CST); }
static inline int32_t Nova_AtomicI32_method_fetch_or_MemOrdering(NovaValue_AtomicI32* a, int32_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_or(&a->v, v, nova_mo_c(ord)); }
static inline int32_t Nova_AtomicI32_method_fetch_or_i32(NovaValue_AtomicI32* a, int32_t v) { return __atomic_fetch_or(&a->v, v, __ATOMIC_SEQ_CST); }
static inline int32_t Nova_AtomicI32_method_fetch_and_MemOrdering(NovaValue_AtomicI32* a, int32_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_and(&a->v, v, nova_mo_c(ord)); }
static inline int32_t Nova_AtomicI32_method_fetch_and_i32(NovaValue_AtomicI32* a, int32_t v) { return __atomic_fetch_and(&a->v, v, __ATOMIC_SEQ_CST); }
static inline int32_t Nova_AtomicI32_method_fetch_xor_MemOrdering(NovaValue_AtomicI32* a, int32_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_xor(&a->v, v, nova_mo_c(ord)); }
static inline int32_t Nova_AtomicI32_method_fetch_xor_i32(NovaValue_AtomicI32* a, int32_t v) { return __atomic_fetch_xor(&a->v, v, __ATOMIC_SEQ_CST); }
static inline int32_t Nova_AtomicI32_method_fetch_max_MemOrdering(NovaValue_AtomicI32* a, int32_t v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); int32_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur < v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, mo, __ATOMIC_RELAXED)) break; } return cur;
}
static inline int32_t Nova_AtomicI32_method_fetch_max_i32(NovaValue_AtomicI32* a, int32_t v) {
    int32_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur < v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; } return cur;
}
static inline int32_t Nova_AtomicI32_method_fetch_min_MemOrdering(NovaValue_AtomicI32* a, int32_t v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); int32_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur > v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, mo, __ATOMIC_RELAXED)) break; } return cur;
}
static inline int32_t Nova_AtomicI32_method_fetch_min_i32(NovaValue_AtomicI32* a, int32_t v) {
    int32_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur > v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; } return cur;
}
static inline int32_t Nova_AtomicI32_method_fetch_nand_MemOrdering(NovaValue_AtomicI32* a, int32_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_nand(&a->v, v, nova_mo_c(ord)); }
static inline int32_t Nova_AtomicI32_method_fetch_nand_i32(NovaValue_AtomicI32* a, int32_t v) { return __atomic_fetch_nand(&a->v, v, __ATOMIC_SEQ_CST); }

/* ── Plan 103.2: AtomicI16 ─────────────────────────────────────── */

typedef struct { int16_t v; } NovaValue_AtomicI16;

/* Plan 248 (wave 3): value-inside — see AtomicI64 comment above. */
static inline NovaValue_AtomicI16 Nova_AtomicI16_static_new(int16_t v) {
    NovaValue_AtomicI16 a; a.v = v; return a;
}
static inline int16_t Nova_AtomicI16_method_load_MemOrdering(const NovaValue_AtomicI16* a, const Nova_MemOrdering* ord) { return __atomic_load_n(&a->v, nova_mo_c(ord)); }
static inline int16_t Nova_AtomicI16_method_load(const NovaValue_AtomicI16* a) { return __atomic_load_n(&a->v, __ATOMIC_SEQ_CST); }
static inline nova_unit Nova_AtomicI16_method_store_MemOrdering(NovaValue_AtomicI16* a, int16_t v, const Nova_MemOrdering* ord) { __atomic_store_n(&a->v, v, nova_mo_c(ord)); return NOVA_UNIT; }
static inline nova_unit Nova_AtomicI16_method_store_i16(NovaValue_AtomicI16* a, int16_t v) { __atomic_store_n(&a->v, v, __ATOMIC_SEQ_CST); return NOVA_UNIT; }
static inline int16_t Nova_AtomicI16_method_swap_MemOrdering(NovaValue_AtomicI16* a, int16_t v, const Nova_MemOrdering* ord) { return __atomic_exchange_n(&a->v, v, nova_mo_c(ord)); }
static inline int16_t Nova_AtomicI16_method_swap_i16(NovaValue_AtomicI16* a, int16_t v) { return __atomic_exchange_n(&a->v, v, __ATOMIC_SEQ_CST); }
static inline NovaTuple_CasRawI16 Nova_AtomicI16_method_cmpxchg(NovaValue_AtomicI16* a, int16_t e, int16_t d, nova_bool weak, const Nova_MemOrdering* s, const Nova_MemOrdering* f) {
    nova_bool ok = (nova_bool)__atomic_compare_exchange_n(&a->v, &e, d, weak, nova_mo_c(s), nova_mo_c(f));
    NovaTuple_CasRawI16 r; r.ok = ok; r.witness = e; return r;
}
static inline int16_t Nova_AtomicI16_method_fetch_add_MemOrdering(NovaValue_AtomicI16* a, int16_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_add(&a->v, v, nova_mo_c(ord)); }
static inline int16_t Nova_AtomicI16_method_fetch_add_i16(NovaValue_AtomicI16* a, int16_t v) { return __atomic_fetch_add(&a->v, v, __ATOMIC_SEQ_CST); }
static inline int16_t Nova_AtomicI16_method_fetch_sub_MemOrdering(NovaValue_AtomicI16* a, int16_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_sub(&a->v, v, nova_mo_c(ord)); }
static inline int16_t Nova_AtomicI16_method_fetch_sub_i16(NovaValue_AtomicI16* a, int16_t v) { return __atomic_fetch_sub(&a->v, v, __ATOMIC_SEQ_CST); }
static inline int16_t Nova_AtomicI16_method_fetch_or_MemOrdering(NovaValue_AtomicI16* a, int16_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_or(&a->v, v, nova_mo_c(ord)); }
static inline int16_t Nova_AtomicI16_method_fetch_or_i16(NovaValue_AtomicI16* a, int16_t v) { return __atomic_fetch_or(&a->v, v, __ATOMIC_SEQ_CST); }
static inline int16_t Nova_AtomicI16_method_fetch_and_MemOrdering(NovaValue_AtomicI16* a, int16_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_and(&a->v, v, nova_mo_c(ord)); }
static inline int16_t Nova_AtomicI16_method_fetch_and_i16(NovaValue_AtomicI16* a, int16_t v) { return __atomic_fetch_and(&a->v, v, __ATOMIC_SEQ_CST); }
static inline int16_t Nova_AtomicI16_method_fetch_xor_MemOrdering(NovaValue_AtomicI16* a, int16_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_xor(&a->v, v, nova_mo_c(ord)); }
static inline int16_t Nova_AtomicI16_method_fetch_xor_i16(NovaValue_AtomicI16* a, int16_t v) { return __atomic_fetch_xor(&a->v, v, __ATOMIC_SEQ_CST); }
static inline int16_t Nova_AtomicI16_method_fetch_max_MemOrdering(NovaValue_AtomicI16* a, int16_t v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); int16_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur < v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, mo, __ATOMIC_RELAXED)) break; } return cur;
}
static inline int16_t Nova_AtomicI16_method_fetch_max_i16(NovaValue_AtomicI16* a, int16_t v) {
    int16_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur < v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; } return cur;
}
static inline int16_t Nova_AtomicI16_method_fetch_min_MemOrdering(NovaValue_AtomicI16* a, int16_t v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); int16_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur > v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, mo, __ATOMIC_RELAXED)) break; } return cur;
}
static inline int16_t Nova_AtomicI16_method_fetch_min_i16(NovaValue_AtomicI16* a, int16_t v) {
    int16_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur > v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; } return cur;
}
static inline int16_t Nova_AtomicI16_method_fetch_nand_MemOrdering(NovaValue_AtomicI16* a, int16_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_nand(&a->v, v, nova_mo_c(ord)); }
static inline int16_t Nova_AtomicI16_method_fetch_nand_i16(NovaValue_AtomicI16* a, int16_t v) { return __atomic_fetch_nand(&a->v, v, __ATOMIC_SEQ_CST); }

/* ── Plan 103.2: AtomicI8 ──────────────────────────────────────── */

typedef struct { int8_t v; } NovaValue_AtomicI8;

/* Plan 248 (wave 3): value-inside — see AtomicI64 comment above. */
static inline NovaValue_AtomicI8 Nova_AtomicI8_static_new(int8_t v) {
    NovaValue_AtomicI8 a; a.v = v; return a;
}
static inline int8_t Nova_AtomicI8_method_load_MemOrdering(const NovaValue_AtomicI8* a, const Nova_MemOrdering* ord) { return __atomic_load_n(&a->v, nova_mo_c(ord)); }
static inline int8_t Nova_AtomicI8_method_load(const NovaValue_AtomicI8* a) { return __atomic_load_n(&a->v, __ATOMIC_SEQ_CST); }
static inline nova_unit Nova_AtomicI8_method_store_MemOrdering(NovaValue_AtomicI8* a, int8_t v, const Nova_MemOrdering* ord) { __atomic_store_n(&a->v, v, nova_mo_c(ord)); return NOVA_UNIT; }
static inline nova_unit Nova_AtomicI8_method_store_i8(NovaValue_AtomicI8* a, int8_t v) { __atomic_store_n(&a->v, v, __ATOMIC_SEQ_CST); return NOVA_UNIT; }
static inline int8_t Nova_AtomicI8_method_swap_MemOrdering(NovaValue_AtomicI8* a, int8_t v, const Nova_MemOrdering* ord) { return __atomic_exchange_n(&a->v, v, nova_mo_c(ord)); }
static inline int8_t Nova_AtomicI8_method_swap_i8(NovaValue_AtomicI8* a, int8_t v) { return __atomic_exchange_n(&a->v, v, __ATOMIC_SEQ_CST); }
static inline NovaTuple_CasRawI8 Nova_AtomicI8_method_cmpxchg(NovaValue_AtomicI8* a, int8_t e, int8_t d, nova_bool weak, const Nova_MemOrdering* s, const Nova_MemOrdering* f) {
    nova_bool ok = (nova_bool)__atomic_compare_exchange_n(&a->v, &e, d, weak, nova_mo_c(s), nova_mo_c(f));
    NovaTuple_CasRawI8 r; r.ok = ok; r.witness = e; return r;
}
static inline int8_t Nova_AtomicI8_method_fetch_add_MemOrdering(NovaValue_AtomicI8* a, int8_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_add(&a->v, v, nova_mo_c(ord)); }
static inline int8_t Nova_AtomicI8_method_fetch_add_i8(NovaValue_AtomicI8* a, int8_t v) { return __atomic_fetch_add(&a->v, v, __ATOMIC_SEQ_CST); }
static inline int8_t Nova_AtomicI8_method_fetch_sub_MemOrdering(NovaValue_AtomicI8* a, int8_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_sub(&a->v, v, nova_mo_c(ord)); }
static inline int8_t Nova_AtomicI8_method_fetch_sub_i8(NovaValue_AtomicI8* a, int8_t v) { return __atomic_fetch_sub(&a->v, v, __ATOMIC_SEQ_CST); }
static inline int8_t Nova_AtomicI8_method_fetch_or_MemOrdering(NovaValue_AtomicI8* a, int8_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_or(&a->v, v, nova_mo_c(ord)); }
static inline int8_t Nova_AtomicI8_method_fetch_or_i8(NovaValue_AtomicI8* a, int8_t v) { return __atomic_fetch_or(&a->v, v, __ATOMIC_SEQ_CST); }
static inline int8_t Nova_AtomicI8_method_fetch_and_MemOrdering(NovaValue_AtomicI8* a, int8_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_and(&a->v, v, nova_mo_c(ord)); }
static inline int8_t Nova_AtomicI8_method_fetch_and_i8(NovaValue_AtomicI8* a, int8_t v) { return __atomic_fetch_and(&a->v, v, __ATOMIC_SEQ_CST); }
static inline int8_t Nova_AtomicI8_method_fetch_xor_MemOrdering(NovaValue_AtomicI8* a, int8_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_xor(&a->v, v, nova_mo_c(ord)); }
static inline int8_t Nova_AtomicI8_method_fetch_xor_i8(NovaValue_AtomicI8* a, int8_t v) { return __atomic_fetch_xor(&a->v, v, __ATOMIC_SEQ_CST); }
static inline int8_t Nova_AtomicI8_method_fetch_max_MemOrdering(NovaValue_AtomicI8* a, int8_t v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); int8_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur < v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, mo, __ATOMIC_RELAXED)) break; } return cur;
}
static inline int8_t Nova_AtomicI8_method_fetch_max_i8(NovaValue_AtomicI8* a, int8_t v) {
    int8_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur < v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; } return cur;
}
static inline int8_t Nova_AtomicI8_method_fetch_min_MemOrdering(NovaValue_AtomicI8* a, int8_t v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); int8_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur > v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, mo, __ATOMIC_RELAXED)) break; } return cur;
}
static inline int8_t Nova_AtomicI8_method_fetch_min_i8(NovaValue_AtomicI8* a, int8_t v) {
    int8_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur > v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; } return cur;
}
static inline int8_t Nova_AtomicI8_method_fetch_nand_MemOrdering(NovaValue_AtomicI8* a, int8_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_nand(&a->v, v, nova_mo_c(ord)); }
static inline int8_t Nova_AtomicI8_method_fetch_nand_i8(NovaValue_AtomicI8* a, int8_t v) { return __atomic_fetch_nand(&a->v, v, __ATOMIC_SEQ_CST); }

/* ── Plan 103.2: AtomicU64 ─────────────────────────────────────── */

typedef struct { uint64_t v; } NovaValue_AtomicU64;

/* Plan 248 (wave 3): value-inside — see AtomicI64 comment above. */
static inline NovaValue_AtomicU64 Nova_AtomicU64_static_new(uint64_t v) {
    NovaValue_AtomicU64 a; a.v = v; return a;
}
static inline uint64_t Nova_AtomicU64_method_load_MemOrdering(const NovaValue_AtomicU64* a, const Nova_MemOrdering* ord) { return __atomic_load_n(&a->v, nova_mo_c(ord)); }
static inline uint64_t Nova_AtomicU64_method_load(const NovaValue_AtomicU64* a) { return __atomic_load_n(&a->v, __ATOMIC_SEQ_CST); }
static inline nova_unit Nova_AtomicU64_method_store_MemOrdering(NovaValue_AtomicU64* a, uint64_t v, const Nova_MemOrdering* ord) { __atomic_store_n(&a->v, v, nova_mo_c(ord)); return NOVA_UNIT; }
static inline nova_unit Nova_AtomicU64_method_store_u64(NovaValue_AtomicU64* a, uint64_t v) { __atomic_store_n(&a->v, v, __ATOMIC_SEQ_CST); return NOVA_UNIT; }
static inline uint64_t Nova_AtomicU64_method_swap_MemOrdering(NovaValue_AtomicU64* a, uint64_t v, const Nova_MemOrdering* ord) { return __atomic_exchange_n(&a->v, v, nova_mo_c(ord)); }
static inline uint64_t Nova_AtomicU64_method_swap_u64(NovaValue_AtomicU64* a, uint64_t v) { return __atomic_exchange_n(&a->v, v, __ATOMIC_SEQ_CST); }
static inline NovaTuple_CasRawU64 Nova_AtomicU64_method_cmpxchg(NovaValue_AtomicU64* a, uint64_t e, uint64_t d, nova_bool weak, const Nova_MemOrdering* s, const Nova_MemOrdering* f) {
    nova_bool ok = (nova_bool)__atomic_compare_exchange_n(&a->v, &e, d, weak, nova_mo_c(s), nova_mo_c(f));
    NovaTuple_CasRawU64 r; r.ok = ok; r.witness = e; return r;
}
static inline uint64_t Nova_AtomicU64_method_fetch_add_MemOrdering(NovaValue_AtomicU64* a, uint64_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_add(&a->v, v, nova_mo_c(ord)); }
static inline uint64_t Nova_AtomicU64_method_fetch_add_u64(NovaValue_AtomicU64* a, uint64_t v) { return __atomic_fetch_add(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint64_t Nova_AtomicU64_method_fetch_sub_MemOrdering(NovaValue_AtomicU64* a, uint64_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_sub(&a->v, v, nova_mo_c(ord)); }
static inline uint64_t Nova_AtomicU64_method_fetch_sub_u64(NovaValue_AtomicU64* a, uint64_t v) { return __atomic_fetch_sub(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint64_t Nova_AtomicU64_method_fetch_or_MemOrdering(NovaValue_AtomicU64* a, uint64_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_or(&a->v, v, nova_mo_c(ord)); }
static inline uint64_t Nova_AtomicU64_method_fetch_or_u64(NovaValue_AtomicU64* a, uint64_t v) { return __atomic_fetch_or(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint64_t Nova_AtomicU64_method_fetch_and_MemOrdering(NovaValue_AtomicU64* a, uint64_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_and(&a->v, v, nova_mo_c(ord)); }
static inline uint64_t Nova_AtomicU64_method_fetch_and_u64(NovaValue_AtomicU64* a, uint64_t v) { return __atomic_fetch_and(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint64_t Nova_AtomicU64_method_fetch_xor_MemOrdering(NovaValue_AtomicU64* a, uint64_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_xor(&a->v, v, nova_mo_c(ord)); }
static inline uint64_t Nova_AtomicU64_method_fetch_xor_u64(NovaValue_AtomicU64* a, uint64_t v) { return __atomic_fetch_xor(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint64_t Nova_AtomicU64_method_fetch_max_MemOrdering(NovaValue_AtomicU64* a, uint64_t v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); uint64_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur < v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, mo, __ATOMIC_RELAXED)) break; } return cur;
}
static inline uint64_t Nova_AtomicU64_method_fetch_max_u64(NovaValue_AtomicU64* a, uint64_t v) {
    uint64_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur < v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; } return cur;
}
static inline uint64_t Nova_AtomicU64_method_fetch_min_MemOrdering(NovaValue_AtomicU64* a, uint64_t v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); uint64_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur > v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, mo, __ATOMIC_RELAXED)) break; } return cur;
}
static inline uint64_t Nova_AtomicU64_method_fetch_min_u64(NovaValue_AtomicU64* a, uint64_t v) {
    uint64_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur > v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; } return cur;
}
static inline uint64_t Nova_AtomicU64_method_fetch_nand_MemOrdering(NovaValue_AtomicU64* a, uint64_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_nand(&a->v, v, nova_mo_c(ord)); }
static inline uint64_t Nova_AtomicU64_method_fetch_nand_u64(NovaValue_AtomicU64* a, uint64_t v) { return __atomic_fetch_nand(&a->v, v, __ATOMIC_SEQ_CST); }

/* ── Plan 103.2: AtomicU32 ─────────────────────────────────────── */

typedef struct { uint32_t v; } NovaValue_AtomicU32;

/* Plan 248 (wave 3): value-inside — see AtomicI64 comment above. */
static inline NovaValue_AtomicU32 Nova_AtomicU32_static_new(uint32_t v) {
    NovaValue_AtomicU32 a; a.v = v; return a;
}
static inline uint32_t Nova_AtomicU32_method_load_MemOrdering(const NovaValue_AtomicU32* a, const Nova_MemOrdering* ord) { return __atomic_load_n(&a->v, nova_mo_c(ord)); }
static inline uint32_t Nova_AtomicU32_method_load(const NovaValue_AtomicU32* a) { return __atomic_load_n(&a->v, __ATOMIC_SEQ_CST); }
static inline nova_unit Nova_AtomicU32_method_store_MemOrdering(NovaValue_AtomicU32* a, uint32_t v, const Nova_MemOrdering* ord) { __atomic_store_n(&a->v, v, nova_mo_c(ord)); return NOVA_UNIT; }
static inline nova_unit Nova_AtomicU32_method_store_u32(NovaValue_AtomicU32* a, uint32_t v) { __atomic_store_n(&a->v, v, __ATOMIC_SEQ_CST); return NOVA_UNIT; }
static inline uint32_t Nova_AtomicU32_method_swap_MemOrdering(NovaValue_AtomicU32* a, uint32_t v, const Nova_MemOrdering* ord) { return __atomic_exchange_n(&a->v, v, nova_mo_c(ord)); }
static inline uint32_t Nova_AtomicU32_method_swap_u32(NovaValue_AtomicU32* a, uint32_t v) { return __atomic_exchange_n(&a->v, v, __ATOMIC_SEQ_CST); }
static inline NovaTuple_CasRawU32 Nova_AtomicU32_method_cmpxchg(NovaValue_AtomicU32* a, uint32_t e, uint32_t d, nova_bool weak, const Nova_MemOrdering* s, const Nova_MemOrdering* f) {
    nova_bool ok = (nova_bool)__atomic_compare_exchange_n(&a->v, &e, d, weak, nova_mo_c(s), nova_mo_c(f));
    NovaTuple_CasRawU32 r; r.ok = ok; r.witness = e; return r;
}
static inline uint32_t Nova_AtomicU32_method_fetch_add_MemOrdering(NovaValue_AtomicU32* a, uint32_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_add(&a->v, v, nova_mo_c(ord)); }
static inline uint32_t Nova_AtomicU32_method_fetch_add_u32(NovaValue_AtomicU32* a, uint32_t v) { return __atomic_fetch_add(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint32_t Nova_AtomicU32_method_fetch_sub_MemOrdering(NovaValue_AtomicU32* a, uint32_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_sub(&a->v, v, nova_mo_c(ord)); }
static inline uint32_t Nova_AtomicU32_method_fetch_sub_u32(NovaValue_AtomicU32* a, uint32_t v) { return __atomic_fetch_sub(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint32_t Nova_AtomicU32_method_fetch_or_MemOrdering(NovaValue_AtomicU32* a, uint32_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_or(&a->v, v, nova_mo_c(ord)); }
static inline uint32_t Nova_AtomicU32_method_fetch_or_u32(NovaValue_AtomicU32* a, uint32_t v) { return __atomic_fetch_or(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint32_t Nova_AtomicU32_method_fetch_and_MemOrdering(NovaValue_AtomicU32* a, uint32_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_and(&a->v, v, nova_mo_c(ord)); }
static inline uint32_t Nova_AtomicU32_method_fetch_and_u32(NovaValue_AtomicU32* a, uint32_t v) { return __atomic_fetch_and(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint32_t Nova_AtomicU32_method_fetch_xor_MemOrdering(NovaValue_AtomicU32* a, uint32_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_xor(&a->v, v, nova_mo_c(ord)); }
static inline uint32_t Nova_AtomicU32_method_fetch_xor_u32(NovaValue_AtomicU32* a, uint32_t v) { return __atomic_fetch_xor(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint32_t Nova_AtomicU32_method_fetch_max_MemOrdering(NovaValue_AtomicU32* a, uint32_t v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); uint32_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur < v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, mo, __ATOMIC_RELAXED)) break; } return cur;
}
static inline uint32_t Nova_AtomicU32_method_fetch_max_u32(NovaValue_AtomicU32* a, uint32_t v) {
    uint32_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur < v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; } return cur;
}
static inline uint32_t Nova_AtomicU32_method_fetch_min_MemOrdering(NovaValue_AtomicU32* a, uint32_t v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); uint32_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur > v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, mo, __ATOMIC_RELAXED)) break; } return cur;
}
static inline uint32_t Nova_AtomicU32_method_fetch_min_u32(NovaValue_AtomicU32* a, uint32_t v) {
    uint32_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur > v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; } return cur;
}
static inline uint32_t Nova_AtomicU32_method_fetch_nand_MemOrdering(NovaValue_AtomicU32* a, uint32_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_nand(&a->v, v, nova_mo_c(ord)); }
static inline uint32_t Nova_AtomicU32_method_fetch_nand_u32(NovaValue_AtomicU32* a, uint32_t v) { return __atomic_fetch_nand(&a->v, v, __ATOMIC_SEQ_CST); }

/* ── Plan 103.2: AtomicU16 ─────────────────────────────────────── */

typedef struct { uint16_t v; } NovaValue_AtomicU16;

/* Plan 248 (wave 3): value-inside — see AtomicI64 comment above. */
static inline NovaValue_AtomicU16 Nova_AtomicU16_static_new(uint16_t v) {
    NovaValue_AtomicU16 a; a.v = v; return a;
}
static inline uint16_t Nova_AtomicU16_method_load_MemOrdering(const NovaValue_AtomicU16* a, const Nova_MemOrdering* ord) { return __atomic_load_n(&a->v, nova_mo_c(ord)); }
static inline uint16_t Nova_AtomicU16_method_load(const NovaValue_AtomicU16* a) { return __atomic_load_n(&a->v, __ATOMIC_SEQ_CST); }
static inline nova_unit Nova_AtomicU16_method_store_MemOrdering(NovaValue_AtomicU16* a, uint16_t v, const Nova_MemOrdering* ord) { __atomic_store_n(&a->v, v, nova_mo_c(ord)); return NOVA_UNIT; }
static inline nova_unit Nova_AtomicU16_method_store_u16(NovaValue_AtomicU16* a, uint16_t v) { __atomic_store_n(&a->v, v, __ATOMIC_SEQ_CST); return NOVA_UNIT; }
static inline uint16_t Nova_AtomicU16_method_swap_MemOrdering(NovaValue_AtomicU16* a, uint16_t v, const Nova_MemOrdering* ord) { return __atomic_exchange_n(&a->v, v, nova_mo_c(ord)); }
static inline uint16_t Nova_AtomicU16_method_swap_u16(NovaValue_AtomicU16* a, uint16_t v) { return __atomic_exchange_n(&a->v, v, __ATOMIC_SEQ_CST); }
static inline NovaTuple_CasRawU16 Nova_AtomicU16_method_cmpxchg(NovaValue_AtomicU16* a, uint16_t e, uint16_t d, nova_bool weak, const Nova_MemOrdering* s, const Nova_MemOrdering* f) {
    nova_bool ok = (nova_bool)__atomic_compare_exchange_n(&a->v, &e, d, weak, nova_mo_c(s), nova_mo_c(f));
    NovaTuple_CasRawU16 r; r.ok = ok; r.witness = e; return r;
}
static inline uint16_t Nova_AtomicU16_method_fetch_add_MemOrdering(NovaValue_AtomicU16* a, uint16_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_add(&a->v, v, nova_mo_c(ord)); }
static inline uint16_t Nova_AtomicU16_method_fetch_add_u16(NovaValue_AtomicU16* a, uint16_t v) { return __atomic_fetch_add(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint16_t Nova_AtomicU16_method_fetch_sub_MemOrdering(NovaValue_AtomicU16* a, uint16_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_sub(&a->v, v, nova_mo_c(ord)); }
static inline uint16_t Nova_AtomicU16_method_fetch_sub_u16(NovaValue_AtomicU16* a, uint16_t v) { return __atomic_fetch_sub(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint16_t Nova_AtomicU16_method_fetch_or_MemOrdering(NovaValue_AtomicU16* a, uint16_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_or(&a->v, v, nova_mo_c(ord)); }
static inline uint16_t Nova_AtomicU16_method_fetch_or_u16(NovaValue_AtomicU16* a, uint16_t v) { return __atomic_fetch_or(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint16_t Nova_AtomicU16_method_fetch_and_MemOrdering(NovaValue_AtomicU16* a, uint16_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_and(&a->v, v, nova_mo_c(ord)); }
static inline uint16_t Nova_AtomicU16_method_fetch_and_u16(NovaValue_AtomicU16* a, uint16_t v) { return __atomic_fetch_and(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint16_t Nova_AtomicU16_method_fetch_xor_MemOrdering(NovaValue_AtomicU16* a, uint16_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_xor(&a->v, v, nova_mo_c(ord)); }
static inline uint16_t Nova_AtomicU16_method_fetch_xor_u16(NovaValue_AtomicU16* a, uint16_t v) { return __atomic_fetch_xor(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint16_t Nova_AtomicU16_method_fetch_max_MemOrdering(NovaValue_AtomicU16* a, uint16_t v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); uint16_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur < v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, mo, __ATOMIC_RELAXED)) break; } return cur;
}
static inline uint16_t Nova_AtomicU16_method_fetch_max_u16(NovaValue_AtomicU16* a, uint16_t v) {
    uint16_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur < v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; } return cur;
}
static inline uint16_t Nova_AtomicU16_method_fetch_min_MemOrdering(NovaValue_AtomicU16* a, uint16_t v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); uint16_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur > v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, mo, __ATOMIC_RELAXED)) break; } return cur;
}
static inline uint16_t Nova_AtomicU16_method_fetch_min_u16(NovaValue_AtomicU16* a, uint16_t v) {
    uint16_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur > v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; } return cur;
}
static inline uint16_t Nova_AtomicU16_method_fetch_nand_MemOrdering(NovaValue_AtomicU16* a, uint16_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_nand(&a->v, v, nova_mo_c(ord)); }
static inline uint16_t Nova_AtomicU16_method_fetch_nand_u16(NovaValue_AtomicU16* a, uint16_t v) { return __atomic_fetch_nand(&a->v, v, __ATOMIC_SEQ_CST); }

/* ── Plan 103.2: AtomicU8 ──────────────────────────────────────── */

typedef struct { uint8_t v; } NovaValue_AtomicU8;

/* Plan 248 (wave 3): value-inside — see AtomicI64 comment above. */
static inline NovaValue_AtomicU8 Nova_AtomicU8_static_new(nova_byte v) {
    NovaValue_AtomicU8 a; a.v = (uint8_t)v; return a;
}
static inline nova_byte Nova_AtomicU8_method_load_MemOrdering(const NovaValue_AtomicU8* a, const Nova_MemOrdering* ord) { return (nova_byte)__atomic_load_n(&a->v, nova_mo_c(ord)); }
static inline nova_byte Nova_AtomicU8_method_load(const NovaValue_AtomicU8* a) { return (nova_byte)__atomic_load_n(&a->v, __ATOMIC_SEQ_CST); }
static inline nova_unit Nova_AtomicU8_method_store_MemOrdering(NovaValue_AtomicU8* a, nova_byte v, const Nova_MemOrdering* ord) { __atomic_store_n(&a->v, (uint8_t)v, nova_mo_c(ord)); return NOVA_UNIT; }
static inline nova_unit Nova_AtomicU8_method_store_u8(NovaValue_AtomicU8* a, nova_byte v) { __atomic_store_n(&a->v, (uint8_t)v, __ATOMIC_SEQ_CST); return NOVA_UNIT; }
static inline nova_byte Nova_AtomicU8_method_swap_MemOrdering(NovaValue_AtomicU8* a, nova_byte v, const Nova_MemOrdering* ord) { return (nova_byte)__atomic_exchange_n(&a->v, (uint8_t)v, nova_mo_c(ord)); }
static inline nova_byte Nova_AtomicU8_method_swap_u8(NovaValue_AtomicU8* a, nova_byte v) { return (nova_byte)__atomic_exchange_n(&a->v, (uint8_t)v, __ATOMIC_SEQ_CST); }
static inline NovaTuple_CasRawU8 Nova_AtomicU8_method_cmpxchg(NovaValue_AtomicU8* a, nova_byte ev, nova_byte dv, nova_bool weak, const Nova_MemOrdering* s, const Nova_MemOrdering* f) {
    uint8_t e = (uint8_t)ev;
    nova_bool ok = (nova_bool)__atomic_compare_exchange_n(&a->v, &e, (uint8_t)dv, weak, nova_mo_c(s), nova_mo_c(f));
    NovaTuple_CasRawU8 r; r.ok = ok; r.witness = (nova_byte)e; return r;
}
static inline nova_byte Nova_AtomicU8_method_fetch_add_MemOrdering(NovaValue_AtomicU8* a, nova_byte v, const Nova_MemOrdering* ord) { return (nova_byte)__atomic_fetch_add(&a->v, (uint8_t)v, nova_mo_c(ord)); }
static inline nova_byte Nova_AtomicU8_method_fetch_add_u8(NovaValue_AtomicU8* a, nova_byte v) { return (nova_byte)__atomic_fetch_add(&a->v, (uint8_t)v, __ATOMIC_SEQ_CST); }
static inline nova_byte Nova_AtomicU8_method_fetch_sub_MemOrdering(NovaValue_AtomicU8* a, nova_byte v, const Nova_MemOrdering* ord) { return (nova_byte)__atomic_fetch_sub(&a->v, (uint8_t)v, nova_mo_c(ord)); }
static inline nova_byte Nova_AtomicU8_method_fetch_sub_u8(NovaValue_AtomicU8* a, nova_byte v) { return (nova_byte)__atomic_fetch_sub(&a->v, (uint8_t)v, __ATOMIC_SEQ_CST); }
static inline nova_byte Nova_AtomicU8_method_fetch_or_MemOrdering(NovaValue_AtomicU8* a, nova_byte v, const Nova_MemOrdering* ord) { return (nova_byte)__atomic_fetch_or(&a->v, (uint8_t)v, nova_mo_c(ord)); }
static inline nova_byte Nova_AtomicU8_method_fetch_or_u8(NovaValue_AtomicU8* a, nova_byte v) { return (nova_byte)__atomic_fetch_or(&a->v, (uint8_t)v, __ATOMIC_SEQ_CST); }
static inline nova_byte Nova_AtomicU8_method_fetch_and_MemOrdering(NovaValue_AtomicU8* a, nova_byte v, const Nova_MemOrdering* ord) { return (nova_byte)__atomic_fetch_and(&a->v, (uint8_t)v, nova_mo_c(ord)); }
static inline nova_byte Nova_AtomicU8_method_fetch_and_u8(NovaValue_AtomicU8* a, nova_byte v) { return (nova_byte)__atomic_fetch_and(&a->v, (uint8_t)v, __ATOMIC_SEQ_CST); }
static inline nova_byte Nova_AtomicU8_method_fetch_xor_MemOrdering(NovaValue_AtomicU8* a, nova_byte v, const Nova_MemOrdering* ord) { return (nova_byte)__atomic_fetch_xor(&a->v, (uint8_t)v, nova_mo_c(ord)); }
static inline nova_byte Nova_AtomicU8_method_fetch_xor_u8(NovaValue_AtomicU8* a, nova_byte v) { return (nova_byte)__atomic_fetch_xor(&a->v, (uint8_t)v, __ATOMIC_SEQ_CST); }
static inline nova_byte Nova_AtomicU8_method_fetch_max_MemOrdering(NovaValue_AtomicU8* a, nova_byte v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); uint8_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED), vv = (uint8_t)v;
    while (cur < vv) { if (__atomic_compare_exchange_n(&a->v, &cur, vv, true, mo, __ATOMIC_RELAXED)) break; } return (nova_byte)cur;
}
static inline nova_byte Nova_AtomicU8_method_fetch_max_u8(NovaValue_AtomicU8* a, nova_byte v) {
    uint8_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED), vv = (uint8_t)v;
    while (cur < vv) { if (__atomic_compare_exchange_n(&a->v, &cur, vv, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; } return (nova_byte)cur;
}
static inline nova_byte Nova_AtomicU8_method_fetch_min_MemOrdering(NovaValue_AtomicU8* a, nova_byte v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); uint8_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED), vv = (uint8_t)v;
    while (cur > vv) { if (__atomic_compare_exchange_n(&a->v, &cur, vv, true, mo, __ATOMIC_RELAXED)) break; } return (nova_byte)cur;
}
static inline nova_byte Nova_AtomicU8_method_fetch_min_u8(NovaValue_AtomicU8* a, nova_byte v) {
    uint8_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED), vv = (uint8_t)v;
    while (cur > vv) { if (__atomic_compare_exchange_n(&a->v, &cur, vv, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; } return (nova_byte)cur;
}
static inline nova_byte Nova_AtomicU8_method_fetch_nand_MemOrdering(NovaValue_AtomicU8* a, nova_byte v, const Nova_MemOrdering* ord) { return (nova_byte)__atomic_fetch_nand(&a->v, (uint8_t)v, nova_mo_c(ord)); }
static inline nova_byte Nova_AtomicU8_method_fetch_nand_u8(NovaValue_AtomicU8* a, nova_byte v) { return (nova_byte)__atomic_fetch_nand(&a->v, (uint8_t)v, __ATOMIC_SEQ_CST); }

/* ── Plan 103.2: AtomicInt (int = nova_int = intptr_t, address-sized;
 * Plan 133 — on x64 coincides in width with int64_t). Plan 207
 * (2026-07-16 consolidation): renamed from the `Atomic`+`Isize` spelling;
 * absorbs the slot of the former int32-backed legacy AtomicInt (removed
 * above — its
 * new/load/store/fetch_add/fetch_sub/compare_exchange calls are covered
 * 1:1 by this type's SeqCst-default overloads). ────────────────────── */

typedef struct { nova_int v; } NovaValue_AtomicInt;

/* Plan 248 (wave 3): value-inside — see AtomicI64 comment above. */
static inline NovaValue_AtomicInt Nova_AtomicInt_static_new(nova_int v) {
    NovaValue_AtomicInt a; a.v = v; return a;
}
static inline nova_int Nova_AtomicInt_method_load_MemOrdering(const NovaValue_AtomicInt* a, const Nova_MemOrdering* ord) { return __atomic_load_n(&a->v, nova_mo_c(ord)); }
static inline nova_int Nova_AtomicInt_method_load(const NovaValue_AtomicInt* a) { return __atomic_load_n(&a->v, __ATOMIC_SEQ_CST); }
static inline nova_unit Nova_AtomicInt_method_store_MemOrdering(NovaValue_AtomicInt* a, nova_int v, const Nova_MemOrdering* ord) { __atomic_store_n(&a->v, v, nova_mo_c(ord)); return NOVA_UNIT; }
static inline nova_unit Nova_AtomicInt_method_store_int(NovaValue_AtomicInt* a, nova_int v) { __atomic_store_n(&a->v, v, __ATOMIC_SEQ_CST); return NOVA_UNIT; }
static inline nova_int Nova_AtomicInt_method_swap_MemOrdering(NovaValue_AtomicInt* a, nova_int v, const Nova_MemOrdering* ord) { return __atomic_exchange_n(&a->v, v, nova_mo_c(ord)); }
static inline nova_int Nova_AtomicInt_method_swap_int(NovaValue_AtomicInt* a, nova_int v) { return __atomic_exchange_n(&a->v, v, __ATOMIC_SEQ_CST); }
static inline NovaTuple_CasRawInt Nova_AtomicInt_method_cmpxchg(NovaValue_AtomicInt* a, nova_int e, nova_int d, nova_bool weak, const Nova_MemOrdering* s, const Nova_MemOrdering* f) {
    nova_bool ok = (nova_bool)__atomic_compare_exchange_n(&a->v, &e, d, weak, nova_mo_c(s), nova_mo_c(f));
    NovaTuple_CasRawInt r; r.ok = ok; r.witness = e; return r;
}

/* Plan 244 (owner 2026-12-06): AtomicPtrRaw — the raw pointer carrier of
 * `AtomicPtrCell[T]` (std/src/runtime/sync.nv). One pointer word with the
 * AtomicInt ordering surface; the .nv layer types it per T (`*()` = void*).
 * Single-declaration methods carry no overload suffix (the Mutex
 * `lock_for` convention). */
typedef struct { void* p; } NovaValue_AtomicPtrRaw;
typedef struct { nova_bool ok; void* witness; } NovaValue_CasRawPtr;

static inline NovaValue_AtomicPtrRaw Nova_AtomicPtrRaw_static_new(void* p) {
    NovaValue_AtomicPtrRaw a; a.p = p; return a;
}
static inline void* Nova_AtomicPtrRaw_method_load(const NovaValue_AtomicPtrRaw* a, const Nova_MemOrdering* ord) { return __atomic_load_n(&a->p, nova_mo_c(ord)); }
static inline nova_unit Nova_AtomicPtrRaw_method_store(NovaValue_AtomicPtrRaw* a, void* p, const Nova_MemOrdering* ord) { __atomic_store_n(&a->p, p, nova_mo_c(ord)); return NOVA_UNIT; }
static inline void* Nova_AtomicPtrRaw_method_swap(NovaValue_AtomicPtrRaw* a, void* p, const Nova_MemOrdering* ord) { return __atomic_exchange_n(&a->p, p, nova_mo_c(ord)); }
static inline NovaValue_CasRawPtr Nova_AtomicPtrRaw_method_cmpxchg(NovaValue_AtomicPtrRaw* a, void* e, void* d, nova_bool weak, const Nova_MemOrdering* s, const Nova_MemOrdering* f) {
    nova_bool ok = (nova_bool)__atomic_compare_exchange_n(&a->p, &e, d, weak, nova_mo_c(s), nova_mo_c(f));
    NovaValue_CasRawPtr r; r.ok = ok; r.witness = e; return r;
}
static inline nova_int Nova_AtomicInt_method_fetch_add_MemOrdering(NovaValue_AtomicInt* a, nova_int v, const Nova_MemOrdering* ord) { return __atomic_fetch_add(&a->v, v, nova_mo_c(ord)); }
static inline nova_int Nova_AtomicInt_method_fetch_add_int(NovaValue_AtomicInt* a, nova_int v) { return __atomic_fetch_add(&a->v, v, __ATOMIC_SEQ_CST); }
static inline nova_int Nova_AtomicInt_method_fetch_sub_MemOrdering(NovaValue_AtomicInt* a, nova_int v, const Nova_MemOrdering* ord) { return __atomic_fetch_sub(&a->v, v, nova_mo_c(ord)); }
static inline nova_int Nova_AtomicInt_method_fetch_sub_int(NovaValue_AtomicInt* a, nova_int v) { return __atomic_fetch_sub(&a->v, v, __ATOMIC_SEQ_CST); }
static inline nova_int Nova_AtomicInt_method_fetch_or_MemOrdering(NovaValue_AtomicInt* a, nova_int v, const Nova_MemOrdering* ord) { return __atomic_fetch_or(&a->v, v, nova_mo_c(ord)); }
static inline nova_int Nova_AtomicInt_method_fetch_or_int(NovaValue_AtomicInt* a, nova_int v) { return __atomic_fetch_or(&a->v, v, __ATOMIC_SEQ_CST); }
static inline nova_int Nova_AtomicInt_method_fetch_and_MemOrdering(NovaValue_AtomicInt* a, nova_int v, const Nova_MemOrdering* ord) { return __atomic_fetch_and(&a->v, v, nova_mo_c(ord)); }
static inline nova_int Nova_AtomicInt_method_fetch_and_int(NovaValue_AtomicInt* a, nova_int v) { return __atomic_fetch_and(&a->v, v, __ATOMIC_SEQ_CST); }
static inline nova_int Nova_AtomicInt_method_fetch_xor_MemOrdering(NovaValue_AtomicInt* a, nova_int v, const Nova_MemOrdering* ord) { return __atomic_fetch_xor(&a->v, v, nova_mo_c(ord)); }
static inline nova_int Nova_AtomicInt_method_fetch_xor_int(NovaValue_AtomicInt* a, nova_int v) { return __atomic_fetch_xor(&a->v, v, __ATOMIC_SEQ_CST); }
static inline nova_int Nova_AtomicInt_method_fetch_max_MemOrdering(NovaValue_AtomicInt* a, nova_int v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); nova_int cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur < v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, mo, __ATOMIC_RELAXED)) break; } return cur;
}
static inline nova_int Nova_AtomicInt_method_fetch_max_int(NovaValue_AtomicInt* a, nova_int v) {
    nova_int cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur < v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; } return cur;
}
static inline nova_int Nova_AtomicInt_method_fetch_min_MemOrdering(NovaValue_AtomicInt* a, nova_int v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); nova_int cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur > v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, mo, __ATOMIC_RELAXED)) break; } return cur;
}
static inline nova_int Nova_AtomicInt_method_fetch_min_int(NovaValue_AtomicInt* a, nova_int v) {
    nova_int cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur > v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; } return cur;
}
static inline nova_int Nova_AtomicInt_method_fetch_nand_MemOrdering(NovaValue_AtomicInt* a, nova_int v, const Nova_MemOrdering* ord) { return __atomic_fetch_nand(&a->v, v, nova_mo_c(ord)); }
static inline nova_int Nova_AtomicInt_method_fetch_nand_int(NovaValue_AtomicInt* a, nova_int v) { return __atomic_fetch_nand(&a->v, v, __ATOMIC_SEQ_CST); }

/* ── Plan 103.2: AtomicUint (uint = nova_uint = uintptr_t, address-sized;
 * Plan 133 — on x64 coincides in width with uint64_t). Plan 207
 * (2026-07-16 consolidation): renamed from the `Atomic`+`Usize` spelling. */

typedef struct { uint64_t v; } NovaValue_AtomicUint;

/* Plan 248 (wave 3): value-inside — see AtomicI64 comment above. */
static inline NovaValue_AtomicUint Nova_AtomicUint_static_new(uint64_t v) {
    NovaValue_AtomicUint a; a.v = v; return a;
}
static inline uint64_t Nova_AtomicUint_method_load_MemOrdering(const NovaValue_AtomicUint* a, const Nova_MemOrdering* ord) { return __atomic_load_n(&a->v, nova_mo_c(ord)); }
static inline uint64_t Nova_AtomicUint_method_load(const NovaValue_AtomicUint* a) { return __atomic_load_n(&a->v, __ATOMIC_SEQ_CST); }
static inline nova_unit Nova_AtomicUint_method_store_MemOrdering(NovaValue_AtomicUint* a, uint64_t v, const Nova_MemOrdering* ord) { __atomic_store_n(&a->v, v, nova_mo_c(ord)); return NOVA_UNIT; }
static inline nova_unit Nova_AtomicUint_method_store_uint(NovaValue_AtomicUint* a, uint64_t v) { __atomic_store_n(&a->v, v, __ATOMIC_SEQ_CST); return NOVA_UNIT; }
static inline uint64_t Nova_AtomicUint_method_swap_MemOrdering(NovaValue_AtomicUint* a, uint64_t v, const Nova_MemOrdering* ord) { return __atomic_exchange_n(&a->v, v, nova_mo_c(ord)); }
static inline uint64_t Nova_AtomicUint_method_swap_uint(NovaValue_AtomicUint* a, uint64_t v) { return __atomic_exchange_n(&a->v, v, __ATOMIC_SEQ_CST); }
static inline NovaTuple_CasRawUint Nova_AtomicUint_method_cmpxchg(NovaValue_AtomicUint* a, uint64_t e, uint64_t d, nova_bool weak, const Nova_MemOrdering* s, const Nova_MemOrdering* f) {
    nova_bool ok = (nova_bool)__atomic_compare_exchange_n(&a->v, &e, d, weak, nova_mo_c(s), nova_mo_c(f));
    NovaTuple_CasRawUint r; r.ok = ok; r.witness = e; return r;
}
static inline uint64_t Nova_AtomicUint_method_fetch_add_MemOrdering(NovaValue_AtomicUint* a, uint64_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_add(&a->v, v, nova_mo_c(ord)); }
static inline uint64_t Nova_AtomicUint_method_fetch_add_uint(NovaValue_AtomicUint* a, uint64_t v) { return __atomic_fetch_add(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint64_t Nova_AtomicUint_method_fetch_sub_MemOrdering(NovaValue_AtomicUint* a, uint64_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_sub(&a->v, v, nova_mo_c(ord)); }
static inline uint64_t Nova_AtomicUint_method_fetch_sub_uint(NovaValue_AtomicUint* a, uint64_t v) { return __atomic_fetch_sub(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint64_t Nova_AtomicUint_method_fetch_or_MemOrdering(NovaValue_AtomicUint* a, uint64_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_or(&a->v, v, nova_mo_c(ord)); }
static inline uint64_t Nova_AtomicUint_method_fetch_or_uint(NovaValue_AtomicUint* a, uint64_t v) { return __atomic_fetch_or(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint64_t Nova_AtomicUint_method_fetch_and_MemOrdering(NovaValue_AtomicUint* a, uint64_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_and(&a->v, v, nova_mo_c(ord)); }
static inline uint64_t Nova_AtomicUint_method_fetch_and_uint(NovaValue_AtomicUint* a, uint64_t v) { return __atomic_fetch_and(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint64_t Nova_AtomicUint_method_fetch_xor_MemOrdering(NovaValue_AtomicUint* a, uint64_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_xor(&a->v, v, nova_mo_c(ord)); }
static inline uint64_t Nova_AtomicUint_method_fetch_xor_uint(NovaValue_AtomicUint* a, uint64_t v) { return __atomic_fetch_xor(&a->v, v, __ATOMIC_SEQ_CST); }
static inline uint64_t Nova_AtomicUint_method_fetch_max_MemOrdering(NovaValue_AtomicUint* a, uint64_t v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); uint64_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur < v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, mo, __ATOMIC_RELAXED)) break; } return cur;
}
static inline uint64_t Nova_AtomicUint_method_fetch_max_uint(NovaValue_AtomicUint* a, uint64_t v) {
    uint64_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur < v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; } return cur;
}
static inline uint64_t Nova_AtomicUint_method_fetch_min_MemOrdering(NovaValue_AtomicUint* a, uint64_t v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord); uint64_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur > v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, mo, __ATOMIC_RELAXED)) break; } return cur;
}
static inline uint64_t Nova_AtomicUint_method_fetch_min_uint(NovaValue_AtomicUint* a, uint64_t v) {
    uint64_t cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (cur > v) { if (__atomic_compare_exchange_n(&a->v, &cur, v, true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) break; } return cur;
}
static inline uint64_t Nova_AtomicUint_method_fetch_nand_MemOrdering(NovaValue_AtomicUint* a, uint64_t v, const Nova_MemOrdering* ord) { return __atomic_fetch_nand(&a->v, v, nova_mo_c(ord)); }
static inline uint64_t Nova_AtomicUint_method_fetch_nand_uint(NovaValue_AtomicUint* a, uint64_t v) { return __atomic_fetch_nand(&a->v, v, __ATOMIC_SEQ_CST); }

/* ── AtomicBool ────────────────────────────────────────────────── */

/* AtomicBool wraps nova_atomic_bool (bool). Useful for flags that are set
 * once (e.g., cancel sentinels) or toggled atomically.
 *
 * Plan 103.2: all methods now have both a default (SeqCst) and an
 * explicit-ordering variant. Suffix rule (last-param): methods with a bool
 * param get _bool suffix, methods with MemOrdering get _MemOrdering suffix.
 * load() has 0 params → no suffix (two overloads: load vs load_MemOrdering). */
typedef struct {
    nova_atomic_bool v;
} NovaValue_AtomicBool;

/* Plan 248 (wave 3): value-inside — see AtomicI64 comment above. */
static inline NovaValue_AtomicBool Nova_AtomicBool_static_new(nova_bool v) {
    NovaValue_AtomicBool a;
    a.v = (bool)v;
    return a;
}

/* load(): 0 params → no suffix; load_MemOrdering: explicit. */
static inline nova_bool Nova_AtomicBool_method_load(const NovaValue_AtomicBool* a) {
    return (nova_bool)__atomic_load_n(&a->v, __ATOMIC_SEQ_CST);
}
static inline nova_bool Nova_AtomicBool_method_load_MemOrdering(const NovaValue_AtomicBool* a, const Nova_MemOrdering* ord) {
    return (nova_bool)__atomic_load_n(&a->v, nova_mo_c(ord));
}

/* store_bool / store_MemOrdering. */
static inline nova_unit Nova_AtomicBool_method_store_bool(NovaValue_AtomicBool* a, nova_bool v) {
    __atomic_store_n(&a->v, (bool)v, __ATOMIC_SEQ_CST);
    return NOVA_UNIT;
}
static inline nova_unit Nova_AtomicBool_method_store_MemOrdering(NovaValue_AtomicBool* a, nova_bool v, const Nova_MemOrdering* ord) {
    __atomic_store_n(&a->v, (bool)v, nova_mo_c(ord));
    return NOVA_UNIT;
}

/* swap_bool / swap_MemOrdering. */
static inline nova_bool Nova_AtomicBool_method_swap_bool(NovaValue_AtomicBool* a, nova_bool v) {
    return (nova_bool)__atomic_exchange_n(&a->v, (bool)v, __ATOMIC_SEQ_CST);
}
static inline nova_bool Nova_AtomicBool_method_swap_MemOrdering(NovaValue_AtomicBool* a, nova_bool v, const Nova_MemOrdering* ord) {
    return (nova_bool)__atomic_exchange_n(&a->v, (bool)v, nova_mo_c(ord));
}

/* Plan 207: raw (ok, witness) pair, strong+weak share one intrinsic — public
 * compare_exchange/_weak wrappers (plain .nv fn) build Result[(), bool]. */
static inline NovaTuple_CasRawBool Nova_AtomicBool_method_cmpxchg(
        NovaValue_AtomicBool* a, nova_bool expected_val, nova_bool desired, nova_bool weak,
        const Nova_MemOrdering* success, const Nova_MemOrdering* failure) {
    bool exp = (bool)expected_val;
    nova_bool ok = (nova_bool)__atomic_compare_exchange_n(
        &a->v, &exp, (bool)desired,
        weak, nova_mo_c(success), nova_mo_c(failure));
    NovaTuple_CasRawBool r; r.ok = ok; r.witness = (nova_bool)exp; return r;
}

/* fetch_or_bool / fetch_or_MemOrdering / fetch_and_* / fetch_xor_*.
 *
 * gcc 14+ (incl. 15.2) rejects __atomic_fetch_{or,and,xor} directly on a
 * `_Bool*` operand (nova_atomic_bool == bool) — RMW bitwise builtins on
 * _Bool are refused by design; clang still accepts it, which is why this
 * class only showed up once the WSL toolchain moved to gcc 15. `v`
 * itself stays `bool` (nova_atomic_bool's underlying type is NOT changed —
 * every other nova_atomic_bool site in the runtime, incl. scheduler flags
 * like cancel_requested/stop/started, only ever load/store/exchange it,
 * which gcc allows unmodified). Reimplemented as an explicit load+CAS retry
 * loop — the same idiom this file already uses a few lines up for
 * AtomicI64/I32/... fetch_max/fetch_min — using only __atomic_load_n /
 * __atomic_compare_exchange_n on the bool, both of which gcc permits (see
 * Nova_AtomicBool_method_cmpxchg above, unaffected by this restriction).
 * Ordering/semantics unchanged: for a boolean value in {0,1}, bitwise
 * OR/AND/XOR is identical to logical OR/AND/XOR, and the loop returns the
 * value observed immediately before the winning CAS — exactly what the
 * direct __atomic_fetch_* intrinsic would have returned. */
static inline nova_bool Nova_AtomicBool_method_fetch_or_bool(NovaValue_AtomicBool* a, nova_bool v) {
    bool want = (bool)v;
    bool cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (!__atomic_compare_exchange_n(&a->v, &cur, (bool)(cur | want), true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) { /* cur refreshed by CAS on failure */ }
    return (nova_bool)cur;
}
static inline nova_bool Nova_AtomicBool_method_fetch_or_MemOrdering(NovaValue_AtomicBool* a, nova_bool v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord);
    bool want = (bool)v;
    bool cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (!__atomic_compare_exchange_n(&a->v, &cur, (bool)(cur | want), true, mo, __ATOMIC_RELAXED)) { /* cur refreshed by CAS on failure */ }
    return (nova_bool)cur;
}

static inline nova_bool Nova_AtomicBool_method_fetch_and_bool(NovaValue_AtomicBool* a, nova_bool v) {
    bool want = (bool)v;
    bool cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (!__atomic_compare_exchange_n(&a->v, &cur, (bool)(cur & want), true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) { /* cur refreshed by CAS on failure */ }
    return (nova_bool)cur;
}
static inline nova_bool Nova_AtomicBool_method_fetch_and_MemOrdering(NovaValue_AtomicBool* a, nova_bool v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord);
    bool want = (bool)v;
    bool cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (!__atomic_compare_exchange_n(&a->v, &cur, (bool)(cur & want), true, mo, __ATOMIC_RELAXED)) { /* cur refreshed by CAS on failure */ }
    return (nova_bool)cur;
}

static inline nova_bool Nova_AtomicBool_method_fetch_xor_bool(NovaValue_AtomicBool* a, nova_bool v) {
    bool want = (bool)v;
    bool cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (!__atomic_compare_exchange_n(&a->v, &cur, (bool)(cur ^ want), true, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) { /* cur refreshed by CAS on failure */ }
    return (nova_bool)cur;
}
static inline nova_bool Nova_AtomicBool_method_fetch_xor_MemOrdering(NovaValue_AtomicBool* a, nova_bool v, const Nova_MemOrdering* ord) {
    int mo = nova_mo_c(ord);
    bool want = (bool)v;
    bool cur = __atomic_load_n(&a->v, __ATOMIC_RELAXED);
    while (!__atomic_compare_exchange_n(&a->v, &cur, (bool)(cur ^ want), true, mo, __ATOMIC_RELAXED)) { /* cur refreshed by CAS on failure */ }
    return (nova_bool)cur;
}

/* The four values of a wait's outcome word (rule В6; NovaWaitNode below). */
#define NOVA_WAIT_PENDING    0
#define NOVA_WAIT_GRANTED    1
#define NOVA_WAIT_TIMED_OUT  2
#define NOVA_WAIT_CANCELLED  3


/* ── Registry 221.1 (masked-cancel handoff): wait for the handoff, not for a wake ──
 *
 * Every sync primitive here parks a fiber on a STACK waiter record linked
 * into a list guarded by the primitive's nova_park_mutex_t, with no
 * stop_cb. Its waker dequeues the record under that lock first and wakes
 * the fiber second, so on resume "my record is no longer linked" is the
 * only proof that the handoff (ownership, permits, the count, DONE)
 * took place. The cancel fan-out (and a stale token) wakes the fiber
 * WITHOUT dequeueing it.
 *
 * [item 19 root 3] taught the resume path to tell the two apart by the
 * queue -- but only through nova_sync_cancel_scope(), which is NULL while
 * the fiber's cancel is MASKED (ConsumeScope shield, and the re-acquire of
 * Condvar.wait). Under a mask the check was skipped and the call returned
 * as if handed off: a Mutex guard with the record still queued and the
 * previous owner still inside, a WaitGroup.wait with count > 0, an
 * Once.run with the body still running. The next unlock then handed the
 * primitive to the record of a finished call (measured: a walk of the
 * mutex queue through a dead record, SIGSEGV 60 of 60).
 *
 * nova_sync_wait_handoff is the one resume rule for all of them:
 *  - record gone from the list  -> the handoff (or the timer) happened;
 *  - record linked, cancel observable -> unlink it here (no record of a
 *    finished call stays behind) and let the caller throw CANCEL;
 *  - record linked, nothing to observe -> the wake carried nothing: a
 *    cancel under the mask or a stale token. The D188 R3 shield defers
 *    the throw, and a deferred throw is not a handoff either, so the
 *    waiter parks again and returns only with the real thing. The mask
 *    is the fiber's own, so a masked waiter stays parked until its
 *    waker comes; a shield is bounded by its cleanup by contract.
 * The readiness predicate takes the slot mark BEFORE the park, and the
 * park publishes the slot before it reads the predicate (the Dekker
 * order of nova_sched_park_until, registry No.656): a cancel landing in
 * the re-park window either is read here or finds the slot parked.
 *
 * The caller holds the primitive's lock with the record already linked;
 * the first park releases it. */

/* ── Deferred dispatch (rules В2, В3; Go runtime/sema.go, sync/mutex.go) ──
 *
 * A waker that holds a LOCK OF ITS OWN -- the primitive's -- must not
 * dispatch from under it. nova_goready(co) under that lock pushes the
 * fiber into a deque at once: another worker resumes it, and it turns
 * back on the very lock its waker has not released yet (a Condvar waiter
 * re-takes the notifier's mutex, a Barrier waiter re-locks b->mu). Go
 * readies a sudog only after the semaphore's treap lock is dropped.
 *
 * So every wake under a lock is the pair the park core gives:
 *
 *     _nova_dwake_add(dw, co);            // under the lock: the wake is won,
 *                                         // READY_DEFERRED, no queue
 *     NOVA_DWAKE_EXIT(res, dw, unlock);   // the unlock, THEN the dispatch
 *
 * NOVA_DWAKE_EXIT is the one way out of a critical section that woke
 * somebody: it is one statement, so the completion cannot be forgotten
 * (a fiber left in READY_DEFERRED by a caller that skipped it is never
 * dispatched). The batch lives in the waker's frame: NOVA_DWAKE(dw) declares
 * it, the first block inline, further ones malloc'd only when one critical
 * section wakes more than NOVA_DWAKE_INLINE fibers. A block that cannot be
 * allocated dispatches at once, under the lock: the old order, never a
 * lost wake.
 *
 * Only a WON deferral is remembered. A wake that found the fiber RUNNING
 * (it parks inline on the token), IDLE or DEAD owes nothing, and that
 * fiber may finish before the completion: its pointer is not kept. A won
 * one holds the fiber in READY_DEFERRED -- in no queue, closed to the
 * resume door -- until the completion, so the pointer names a fiber that
 * cannot leave. "Won" is THIS wake's election (_nova_goready_elect), never
 * the fiber's status: READY_DEFERRED says that somebody owes the dispatch,
 * not who. The park-core test door (point 6, registry 221.1, dispatch
 * under the waker's lock) holds a fiber in the same status until the
 * fixture releases it, and its node is still linked: a second wake
 * through the registry that read the status as its own win queued the
 * fiber under the very lock the door stands for. A second waker that
 * lost the election owes nothing; the one that won completes its own
 * dispatch. */

#define NOVA_DWAKE_INLINE 16

typedef struct NovaDWakeBlock {
    struct NovaDWakeBlock* next;
    int                    n;
    mco_coro*              co[NOVA_DWAKE_INLINE];
} NovaDWakeBlock;

typedef struct {
    NovaDWakeBlock* head;
    NovaDWakeBlock* tail;
} NovaDWake;

#define NOVA_DWAKE(name)                                                      \
    NovaDWakeBlock name##_block = { NULL, 0, { 0 } };                        \
    NovaDWake name = { &name##_block, &name##_block }

/* Under the waker's lock: win the wake, hold its dispatch back. */
static inline void _nova_dwake_add(NovaDWake* dw, mco_coro* co) {
    if (!co) return;  /* a record of another file: an OS thread has nothing to park */
    /* The body of nova_goready_deferred, with the election's result kept:
     * the function reports nothing, and the status is not the answer. */
    NovaSpawnCtxBase* base = NULL;
    if (!_nova_goready_elect(co, &base)) return;
    nova_fiber_state_cas(co, NOVA_FIBER_STATE_IDLE, NOVA_FIBER_STATE_READY_DEFERRED);
    NovaDWakeBlock* b = dw->tail;
    if (b->n == NOVA_DWAKE_INLINE) {
        NovaDWakeBlock* nb = (NovaDWakeBlock*)malloc(sizeof(NovaDWakeBlock));
        if (!nb) {
            nova_goready_dispatch_pending(co);
            return;
        }
        nb->next = NULL;
        nb->n    = 0;
        b->next  = nb;
        dw->tail = nb;
        b        = nb;
    }
    b->co[b->n++] = co;
}

/* After the waker's unlock: queue every fiber the critical section woke. */
static inline void _nova_dwake_flush(NovaDWake* dw) {
    NovaDWakeBlock* b = dw->head;
    while (b) {
        for (int i = 0; i < b->n; i++) nova_goready_dispatch_pending(b->co[i]);
        b->n = 0;
        NovaDWakeBlock* next = b->next;
        if (b != dw->head) free(b);
        b = next;
    }
    dw->head->next = NULL;
    dw->tail = dw->head;
}

/* ── Test door (registry 221.1, dispatch under the waker's lock) ─────
 *
 * The order "unlock, THEN dispatch" lives inside one runtime function
 * (Mutex.unlock, Semaphore.release, Condvar.notify): no fixture can stand
 * between the two. The park-core door of point 6 cannot tell them apart
 * either -- it sits on the dispatch tail, which both orders enter. This
 * door stands in the waker's critical section instead: right after its
 * wakes, still under the primitive's lock, it HOLDS the waker's thread
 * until nova_fn_wake_hold_door_release() (10 s at most) -- the time a
 * preempted waker spends there. A fixture orders its steps by HELD and
 * reads, while the lock is held, whether the woken fiber ran. It matches
 * one primitive by address, fires once per arming; unarmed costs one
 * acquire load. Hold a fiber that runs on its own thread (the supervised
 * body): a held worker starves every fiber of its queue. Fixtures only. */

#define NOVA_WAKE_HOLD_DOOR_OFF      0
#define NOVA_WAKE_HOLD_DOOR_ARMED    1
#define NOVA_WAKE_HOLD_DOOR_HELD     2
#define NOVA_WAKE_HOLD_DOOR_RELEASED 3

typedef struct {
    void* res;       /* the primitive whose lock the waker holds */
    int   state;     /* NOVA_WAKE_HOLD_DOOR_* */
    int   releases;  /* bumped by the release */
    int   arrived;   /* a waiter of `res` resumed into the wait's lock
                        take before the waker completed its exit */
} NovaWakeHoldDoor;

static NovaWakeHoldDoor _nova_wake_hold_door = {
    NULL, NOVA_WAKE_HOLD_DOOR_OFF, 0, 0 };

/* A waiter of `res`, right after its park returned and before it takes
 * `res`'s lock to read the queue. Inert unless the door holds the waker
 * of this very primitive. */
static inline void _nova_wake_hold_door_arrived(void* res) {
    if (__atomic_load_n(&_nova_wake_hold_door.state, __ATOMIC_ACQUIRE) !=
        NOVA_WAKE_HOLD_DOOR_HELD) return;
    if (_nova_wake_hold_door.res != res) return;
    __atomic_store_n(&_nova_wake_hold_door.arrived, 1, __ATOMIC_RELEASE);
}

/* The waker completed its exit (the unlock, the dispatch): from here a
 * waiter's arrival is the deferred dispatch itself, not a fault. */
static inline void _nova_wake_hold_door_done(void* res) {
    if (_nova_wake_hold_door.res != res) return;
    int expected = NOVA_WAKE_HOLD_DOOR_HELD;
    __atomic_compare_exchange_n(&_nova_wake_hold_door.state, &expected,
                                NOVA_WAKE_HOLD_DOOR_RELEASED, false,
                                __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE);
}

/* The waker's side, under `res`'s lock, after its wakes and before its
 * unlock. Inert unless armed for this primitive, and unless this critical
 * section woke a fiber (a release that found nobody queued is no waker:
 * the door reports a wake, and a fixture may retry until there is one).
 * Holds the thread. */
static inline void _nova_wake_hold_door_check(void* res, NovaDWake* dw) {
    if (__atomic_load_n(&_nova_wake_hold_door.state, __ATOMIC_ACQUIRE) !=
        NOVA_WAKE_HOLD_DOOR_ARMED) return;
    if (_nova_wake_hold_door.res != res) return;
    if (!dw->head->n) return;
    /* Once HELD is visible the controller can release immediately.
     * Snapshot first so that release cannot become our starting value. */
    int releases = __atomic_load_n(&_nova_wake_hold_door.releases, __ATOMIC_ACQUIRE);
    int expected = NOVA_WAKE_HOLD_DOOR_ARMED;
    if (!__atomic_compare_exchange_n(&_nova_wake_hold_door.state, &expected,
                                     NOVA_WAKE_HOLD_DOOR_HELD, false,
                                     __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) return;
    int64_t ticks = NOVA_TEST_DOOR_TICKS(10 * 1000 * 1000 * 1000LL);
    for (int64_t waited = 0; waited < ticks; waited++) {
        if (__atomic_load_n(&_nova_wake_hold_door.releases, __ATOMIC_ACQUIRE) != releases) break;
        _nova_os_thread_sleep_ns(NOVA_TEST_DOOR_TICK_NS);
    }
    /* Stays HELD until the waker's exit is complete (NOVA_DWAKE_EXIT). */
}

/* Arm for the next waker of `res` that wakes a fiber under its lock. */
static inline nova_unit nova_fn_wake_hold_door_arm(void* res) {
    __atomic_store_n(&_nova_wake_hold_door.arrived, 0, __ATOMIC_RELAXED);
    _nova_wake_hold_door.res = res;
    __atomic_store_n(&_nova_wake_hold_door.state, NOVA_WAKE_HOLD_DOOR_ARMED,
                     __ATOMIC_RELEASE);
    return NOVA_UNIT;
}

/* The door's state (NOVA_WAKE_HOLD_DOOR_*). */
static inline nova_int nova_fn_wake_hold_door_peek(void) {
    return __atomic_load_n(&_nova_wake_hold_door.state, __ATOMIC_ACQUIRE);
}

/* 1: a waiter of the armed primitive resumed into its wait while the
 * waker stood under the lock -- dispatched from under the lock. */
static inline nova_int nova_fn_wake_hold_door_arrived(void) {
    return __atomic_load_n(&_nova_wake_hold_door.arrived, __ATOMIC_ACQUIRE);
}

/* Let the held waker go. A door no waker came for is closed by this too:
 * RELEASED without HELD tells the fixture nobody woke under that lock. */
static inline nova_unit nova_fn_wake_hold_door_release(void) {
    /* Close admission first. If the holder won the CAS, its snapshot
     * already precedes the increment; otherwise nobody can enter. */
    int expected = NOVA_WAKE_HOLD_DOOR_ARMED;
    __atomic_compare_exchange_n(&_nova_wake_hold_door.state, &expected,
                                NOVA_WAKE_HOLD_DOOR_RELEASED, false,
                                __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE);
    __atomic_fetch_add(&_nova_wake_hold_door.releases, 1, __ATOMIC_ACQ_REL);
    return NOVA_UNIT;
}

/* The waker's exit from a critical section that woke fibers: the hold
 * door, the unlock, the dispatch. `unlock_stmt` is a statement. */
#define NOVA_DWAKE_EXIT(res, dw, unlock_stmt)                                \
    do {                                                                     \
        _nova_wake_hold_door_check(res, dw);                                 \
        unlock_stmt;                                                         \
        _nova_dwake_flush(dw);                                               \
        _nova_wake_hold_door_done(res);                                      \
    } while (0)

typedef struct {
    void*    res;     /* the primitive */
    void*    waiter;  /* its stack waiter record */
    void*    mu;      /* nova_park_mutex_t* guarding the list */
    nova_bool (*linked)(void* res, void* waiter);  /* under mu */
    /* unlink / retire run under mu, with the waker's wake batch: what they
     * wake is held back until NOVA_DWAKE_EXIT (the deferred dispatch). */
    void         (*unlink)(void* res, void* waiter, NovaDWake* dw); /* linked() was true */
    void         (*retire)(void* res, void* waiter, NovaDWake* dw); /* after unlink; NULL allowed */
    NovaFiberQueue* scope;
    int      slot;
    int      mark;    /* wait mark, taken at entry */
    int32_t* outcome; /* the wait's one outcome word (NovaWaitNode.outcome); NULL
                         for a waiter of another file. Written CANCELLED here,
                         under mu, by the cancel leave -- the side that unlinks. */
} NovaSyncHandoff;

static void _nova_handoff_unlock_mu(void* mu) {
    nova_park_mutex_unlock((nova_park_mutex_t*)mu);
}

/* The cancel of this wait is observable: its scope is cancelled and the
 * fiber is not masked, or its own slot was interrupted (a direct-body wait
 * under another block's deadline). Same rule as the Condvar wait. */
static nova_bool _nova_handoff_cancel_ready(void* p) {
    NovaSyncHandoff* h = (NovaSyncHandoff*)p;
    if (nova_sync_cancel_scope()) return true;
    return nova_cancel_mask_load(mco_running()) == 0 &&
           nova_sched_wait_interrupted(h->scope, h->slot, h->mark);
}

/* Returns true: the record left the list (handoff or timer).
 * Returns false: the record was still linked and a cancel is observable;
 * it is unlinked and the caller throws CANCEL (nova_sync_throw_wait_cancel).
 * Never returns with the record linked and no cancel to observe. */
static inline nova_bool nova_sync_wait_handoff(NovaSyncHandoff* h) {
    h->mark = nova_sched_wait_mark(h->scope, h->slot);
    for (;;) {
        nova_sched_park_with_unlock_or_ready(h->scope, h->slot,
                                             _nova_handoff_unlock_mu, h->mu,
                                             _nova_handoff_cancel_ready, h);
        /* Test door: resumed -- about to take the primitive's lock. */
        _nova_wake_hold_door_arrived(h->res);
        nova_park_mutex_lock((nova_park_mutex_t*)h->mu);
        if (!h->linked(h->res, h->waiter)) {
            nova_park_mutex_unlock((nova_park_mutex_t*)h->mu);
            return true;
        }
        if (_nova_handoff_cancel_ready(h)) {
            /* The leave may wake the queue behind this record (retire):
             * deferred, completed after the unlock. */
            NOVA_DWAKE(dw);
            if (h->outcome) __atomic_store_n(h->outcome, NOVA_WAIT_CANCELLED, __ATOMIC_RELEASE);
            h->unlink(h->res, h->waiter, &dw);
            if (h->retire) h->retire(h->res, h->waiter, &dw);
            NOVA_DWAKE_EXIT(h->res, &dw, nova_park_mutex_unlock((nova_park_mutex_t*)h->mu));
            return false;
        }
        /* Still linked, nothing to observe: wait on. The park releases
         * the lock. */
    }
}

/* The CANCEL of a wait that ended without its handoff: the scope's own
 * reason or the reason carried by the interrupted owner's slot. */
static inline void nova_sync_throw_wait_cancel(const NovaSyncHandoff* h) {
    (void)h;
    NovaFiberQueue* cs = nova_sync_cancel_scope();
    if (cs) nova_sync_throw_cancel(cs);
    nova_sched_wait_cancelled(NULL);
    /* unreachable */
}

/* ── Wait node (rules В2, В4, В6; docs/dev/mn-coding-conventions.md §16) ──
 *
 * Every waiter record of this file starts with a NovaWaitNode. It is the
 * one place a wait keeps WHO waits and HOW IT ENDED:
 *
 *  - `co` is the parked fiber. The waker reads it under the primitive's
 *    lock, right after it unlinked the record, and wakes BY POINTER
 *    (nova_goready). The waiter cannot leave while the lock is held -- it
 *    has to take that lock to find its record gone -- so the pointer names
 *    a fiber that is still inside this wait (never a record the departed
 *    might have freed: the registry 221.1 class c03a38d85). No wake in
 *    this file addresses a slot.
 *  - `co == NULL`: an OS thread with no fiber (outside every supervised
 *    scope). It has nothing to park, so after a bounded number of attempts
 *    it sleeps on `tw` in the kernel (_nova_thread_wait_wait) until the
 *    waker releases it. It used to spin forever (rule В4).
 *  - `outcome` is the ONE outcome word of the wait (rule В6): PENDING
 *    while the record is linked, then exactly one of GRANTED / TIMED_OUT /
 *    CANCELLED, stored by the side that unlinked the record, under the
 *    primitive's lock, BEFORE the record leaves the list. Ready beats
 *    cancel and timeout because the cancel and the timer both unlink under
 *    that lock: whichever unlinks first writes the word, and the other
 *    side then finds nothing to unlink. */

typedef struct {
    mco_coro*        co;
    NovaFiberQueue*  scope;
    int              slot;
    int32_t          outcome;   /* NOVA_WAIT_*; accessed atomically */
    NovaThreadWait   tw;        /* the thread waiter's sleep word */
} NovaWaitNode;

static inline void _nova_node_init(NovaWaitNode* n) {
    n->co    = mco_running();
    n->scope = _nova_active_scope;
    n->slot  = _nova_active_slot;
    __atomic_store_n(&n->outcome, NOVA_WAIT_PENDING, __ATOMIC_RELAXED);
    _nova_thread_wait_reset(&n->tw);
}

/* True: the caller is a fiber and parks. False: an OS thread sleeps. */
static inline nova_bool _nova_node_fiber(const NovaWaitNode* n) {
    return n->slot >= 0 && n->co != NULL;
}

static inline int32_t _nova_node_outcome(const NovaWaitNode* n) {
    return __atomic_load_n(&n->outcome, __ATOMIC_ACQUIRE);
}

/* Record the outcome and wake the waiter. Called with the primitive's lock
 * held, after the record was unlinked from the primitive's list. A fiber's
 * wake is DEFERRED into `dw` -- there is no other wake under a lock in
 * this file -- and the caller completes it with NOVA_DWAKE_EXIT right
 * after its unlock. A thread waiter has nothing to dispatch: it is
 * signalled where it stands. */
static inline void _nova_node_wake(NovaWaitNode* n, int32_t result, NovaDWake* dw) {
    __atomic_store_n(&n->outcome, result, __ATOMIC_RELEASE);
    if (!n->co) {
        _nova_thread_wait_signal(&n->tw);
    } else {
        _nova_dwake_add(dw, n->co);
    }
}

/* The OS-thread form of the handoff rule: the caller holds mu with the
 * record linked. Same rule as nova_sync_wait_handoff -- return only with
 * the record gone from the list. Returns true: unlinked by the waker (the
 * handoff) -- outcome is the waker's. Returns false: `timeout_ns` passed
 * (negative: no deadline) with the record still linked; it is unlinked
 * here and the outcome is TIMED_OUT. Returns with mu released. */
static nova_bool _nova_thread_wait_handoff(NovaSyncHandoff* h, NovaWaitNode* n,
                                           int64_t timeout_ns) {
    int64_t deadline = timeout_ns < 0 ? -1 : time_monotonic_ns() + timeout_ns;
    for (;;) {
        int64_t remaining = deadline < 0 ? -1 : deadline - time_monotonic_ns();
        if (remaining < 0 && timeout_ns >= 0) remaining = 0;
        nova_park_mutex_unlock((nova_park_mutex_t*)h->mu);
        (void)_nova_thread_wait_wait(&n->tw, remaining);
        nova_park_mutex_lock((nova_park_mutex_t*)h->mu);
        if (!h->linked(h->res, h->waiter)) {
            nova_park_mutex_unlock((nova_park_mutex_t*)h->mu);
            return true;
        }
        if (remaining == 0) {
            NOVA_DWAKE(dw);
            h->unlink(h->res, h->waiter, &dw);
            if (h->retire) h->retire(h->res, h->waiter, &dw);
            __atomic_store_n(&n->outcome, NOVA_WAIT_TIMED_OUT, __ATOMIC_RELEASE);
            NOVA_DWAKE_EXIT(h->res, &dw, nova_park_mutex_unlock((nova_park_mutex_t*)h->mu));
            return false;
        }
        /* Still linked, woken for nothing the lock can show: wait on. */
    }
}

/* The one entry of every wait of this file. The caller holds the
 * primitive's lock with the record linked; returns with the lock released.
 * False: the wait ended without its handoff -- a cancel for a fiber (the
 * caller throws), the deadline for a thread (the outcome is TIMED_OUT). */
static inline nova_bool _nova_wait_handoff(NovaSyncHandoff* h, NovaWaitNode* n,
                                           int64_t timeout_ns) {
    if (_nova_node_fiber(n)) return nova_sync_wait_handoff(h);
    return _nova_thread_wait_handoff(h, n, timeout_ns);
}

/* ── Interrupted body (registry 221.1 №TBD) ─────────────────────────────
 *
 * An unmasked interrupted wait unwinds through the primitive (D442).
 * A protected body can return after an interruption. Detect that case
 * before publishing a result, using the count local to this fiber. */
typedef struct {
    NovaFiberQueue* scope;
    int      slot;
    int      mark;
    int      interrupts;   /* waits of this fiber ended by a cancel so far */
} NovaBodyInterrupt;

static inline void _nova_body_interrupt_mark(NovaBodyInterrupt* b) {
    b->scope = _nova_active_scope;
    b->slot  = _nova_active_slot;
    b->mark  = nova_sched_wait_mark(b->scope, b->slot);
    b->interrupts = nova_sched_interrupt_count();
}

/* The same three readings, one per way the fiber can meet the cancel:
 *  - not masked, the scope it waits under is cancelled (nova_sync_cancel_scope
 *    returns NULL under the mask);
 *  - not masked, its own slot was interrupted since the mark;
 *  - masked: the scope is cancelled for every wait of a cleanup, so that
 *    alone says nothing about THIS body. A body is cut when one of its own
 *    waits was ended by the cancel and returned by its contract: the count
 *    of such waits moved while the body ran. A masked body whose every wait
 *    completed by its own event is not cut, and its result is published.
 *    Before this reading a masked body that returned was never cut: a body
 *    cut under the mask was published as DONE (registry 221.1, the cut body
 *    of Once.call_once under the cancel mask; carrier
 *    spec_tests/conformance/standalone/once_cut_body_under_mask.nv). */
static inline nova_bool _nova_body_interrupted(const NovaBodyInterrupt* b) {
    if (nova_sync_cancel_scope()) return true;
    if (nova_cancel_mask_load(mco_running()) != 0) {
        return nova_sched_interrupt_count() != b->interrupts;
    }
    return nova_sched_wait_interrupted(b->scope, b->slot, b->mark);
}

/* linked/unlink/retire for a doubly-linked waiter list. `res` is the
 * primitive, the record is one of its waiters. */
#define NOVA_HANDOFF_LIST_FN(ResT, WaiterT, head_field, tail_field, tag)          \
static nova_bool _nova_##tag##_handoff_linked(void* res, void* w) {               \
    ResT* r = (ResT*)res;                                                         \
    for (WaiterT* it = r->head_field; it; it = it->next)                          \
        if (it == (WaiterT*)w) return true;                                       \
    return false;                                                                 \
}                                                                                 \
static void _nova_##tag##_handoff_unlink(void* res, void* w, NovaDWake* dw) {      \
    (void)dw; /* unlinks wake nothing; the batch is for the retire that follows */ \
    ResT* r = (ResT*)res;                                                         \
    WaiterT* it = (WaiterT*)w;                                                    \
    if (it->prev) it->prev->next = it->next; else r->head_field = it->next;       \
    if (it->next) it->next->prev = it->prev; else r->tail_field = it->prev;       \
}                                                                                 \
/* A timed waiter that leaves by cancel must make its pending timer a no-op. */ \
static void _nova_##tag##_handoff_retire(void* res, void* w, NovaDWake* dw) {    \
    (void)res; (void)dw;                                                          \
    WaiterT* it = (WaiterT*)w;                                                    \
    if (it->tlf_handle) it->tlf_handle->waiter = NULL;                            \
}

/* ── Plan 103.3: TLF timer state (lock_for / read_for / write_for)
 *
 * NovaMutexTLFHandle is raw-malloc'd (NOT GC-managed). Lifecycle:
 *   allocated in lock_for() before park.
 *   timer_cb or close_cb frees it (via _nova_mutex_tlf_close_cb).
 *
 * Protocol (all under lock's internal mu for serialization):
 *   - lock_for(): alloc handle, enqueue timed waiter, start timer, park.
 *   - On acquire (unlock transfers lock to waiter): set handle->waiter=NULL,
 *     wake fiber. Timer will eventually fire, see waiter==NULL, call uv_close.
 *   - On timeout (timer fires first): remove waiter from queue, set
 *     waiter->timed_out=true, set handle->waiter=NULL, wake fiber, uv_close.
 *   - close_cb: frees handle (raw malloc). */

typedef struct NovaMutexTLFHandle {
    uv_timer_t  timer;    /* embedded; must be first (timer.data=handle) */
    void*       mutex;    /* Nova_Mutex* — forward-compatible (struct defined below) */
    void*       waiter;   /* NovaMutexWaiter* or NULL */
} NovaMutexTLFHandle;

static void _nova_mutex_tlf_close_cb(uv_handle_t* h) {
    free(h->data);   /* free NovaMutexTLFHandle (raw malloc) */
}

/* ── Mutex waiter ──────────────────────────────────────────────── */

typedef struct NovaMutexWaiter {
    NovaWaitNode            node;   /* who waits, and the one outcome word */
    struct NovaMutexWaiter* next;
    struct NovaMutexWaiter* prev;
    /* The unfair lock's starvation clock (Go sync/mutex.go waitStartTime). */
    int64_t                 enqueued_ns;
    /* Plan 103.3: the lock_for() timer. NULL for an untimed waiter and for
     * a thread waiter (its deadline is its own sleep's). */
    NovaMutexTLFHandle*     tlf_handle;
} NovaMutexWaiter;

/* A waiter that waited this long for the unfair lock puts it into
 * starvation mode (Go sync/mutex.go starvationThresholdNs). */
#define NOVA_MUTEX_STARVATION_NS 1000000LL

/* ── Mutex ─────────────────────────────────────────────────────── */

/* The mutex's state word (Go sync/mutex.go's state; the queue under m->mu is
 * its waiter count). The word is THE lock: m->mu guards the queue only, and
 * only the slow paths take it.
 *
 *   NOVA_MUTEX_LOCKED   the owner holds the mutex
 *   NOVA_MUTEX_WAITING  at least one waiter is queued
 *
 *   try_lock() / lock():   CAS 0 -> LOCKED. One atomic instruction when
 *                          nobody holds the mutex.
 *   unlock():              xadd(-LOCKED). One atomic instruction; on the way
 *                          with no waiter it is the whole release.
 *
 * Why the release is a locked instruction and not a store (wait rule В2 read
 * through В4: no exit of a wait may lose a wake). A waiter publishes WAITING
 * and parks; a release written as "read the word; nobody waits; store" has a
 * hole between its read and its write, and a waiter that publishes in that
 * hole sleeps for good on a free mutex: the next lock takes it, and nobody
 * owes the sleeper a wake. A re-read after the store does not close it
 * either -- "store, then load" is the one order a processor may invert, and
 * closing that takes a seq_cst fence, which on x86 is the same `lock`ed
 * instruction and dearer (docs/dev/hunts/vela/2026-12-09-cx8-fibers-unlock-cost.md).
 * The subtract is the cheapest seq_cst store the machine has, and its old
 * value already says whether a waiter is queued. Every exemplar pays it:
 * Go unlock() is an Xadd on the state, parking_lot's unpark a
 * compare_exchange, glibc's and musl's unlock a swap. Carrier of the hole,
 * on the park mutex (the same word protocol): spec_tests/conformance/
 * standalone/park_mutex_unlock_late_sleeper.nv, door point 7.
 *
 * Rule В3: the only deferred unlock is the park's (nova_gopark releases
 * m->mu after the fiber switched out); the waiter publishes WAITING under
 * m->mu BEFORE that park. */
#define NOVA_MUTEX_LOCKED  0x1
#define NOVA_MUTEX_WAITING 0x2

/* Rule В4: the slow path spins on the word this many attempts, then queues.
 * No spin without a bound, and none where nobody else could release: with a
 * single worker the holder is a fiber that cannot run while this one spins
 * (Go sync/mutex.go, CanSpin). The Mutex and the Semaphore share the rule.
 *
 * What the bound has to cover. The default mutex is fair FIFO (D169): a
 * release hands the mutex straight to the head of the queue, and the lock
 * stays taken until that parked fiber is dispatched -- one park/wake
 * latency. A contender that queues behind it makes the next handoff a
 * park/wake too, so once every contender has queued, every operation costs
 * that latency for as long as the contention lasts (measured 13-19 us
 * against 50 ns, docs/dev/hunts/vela/2026-12-11-x3-cas-fast-path.md). The
 * bound is therefore about one wake latency, not "a few stores": a
 * contender that is still spinning when the woken fiber releases takes the
 * mutex from the word, and nobody queues. The spin reads the word and only
 * then makes its one locked attempt, so a waiter burns no bus. */
#define NOVA_MUTEX_SPIN_ATTEMPTS 1024

/* True: another worker may hold the primitive, so a spin can end. */
static inline nova_bool _nova_sync_may_spin(void) {
    return nova_runtime_maxprocs() > 1;
}

/* One pause of the bounded spin of the Mutex and of the Semaphore: THE one
 * spin site of this layer. Every loop that calls it counts its attempts
 * against NOVA_MUTEX_SPIN_ATTEMPTS and parks at the bound (rule В4). */
static inline void _nova_sync_spin_pause(void) {
    _nova_cpu_yield();
}

/* Fair FIFO Mutex (default) / unfair LIFO opt-in (new_unfair()).
 *
 * Fair mode: waiters queued in arrival order; unlock() pops from head.
 * Unfair mode: unlock() pops from tail (LIFO). Higher throughput under
 *   short critical sections; starvation possible.
 *
 * NOT reentrant: lock() from the same fiber that holds the lock deadlocks.
 * unlock() without a matching lock() → unconditional runtime panic (Plan 103.3:
 * same pattern as Nova_Once_method_done — fires in both Dev AND Release builds). */
typedef struct {
    nova_park_mutex_t      mu;       /* guards the waiter list */
    int32_t           st;       /* NOVA_MUTEX_LOCKED | NOVA_MUTEX_WAITING; the lock */
    bool              unfair;   /* Plan 103.3: LIFO pop if true */
    NovaMutexWaiter*  head;
    NovaMutexWaiter*  tail;
    /* Unfair mode only: some waiter waited past the starvation threshold
     * (Go sync/mutex.go mutexStarving). unlock() then hands the lock over in
     * arrival order until the waiter queue runs empty. */
    bool              starving;
    /* Test door only (registry 221.1 masked-cancel handoff): fixture
     * fibers parked in mutex_wait_queued(). NULL unless a fixture uses it. */
    struct NovaTestMutexDoor* _test_door;
} Nova_Mutex;

NOVA_HANDOFF_LIST_FN(Nova_Mutex, NovaMutexWaiter, head, tail, mutex)

/* Under m->mu: the queue is empty -- the word stops saying a waiter is
 * queued. An exchange, not a store: the word is the lock, and a fast
 * try_lock() may be taking it right now. Every path that unlinks the last
 * waiter calls it (the release's handoff, the timer, a cancel). */
static inline void _nova_mutex_waiting_clear(Nova_Mutex* m) {
    if (!m->head)
        __atomic_fetch_and(&m->st, ~(int32_t)NOVA_MUTEX_WAITING, __ATOMIC_ACQ_REL);
}

/* The retire of a waiter that leaves without the handoff (a cancel under
 * m->mu): its pending timer becomes a no-op, and a queue it emptied stops
 * saying a waiter is queued. */
static void _nova_mutex_handoff_retire_and_clear(void* res, void* w, NovaDWake* dw) {
    _nova_mutex_handoff_retire(res, w, dw);
    _nova_mutex_waiting_clear((Nova_Mutex*)res);
}

/* ── Test door (registry 221.1, masked-cancel handoff) ─────────────────
 *
 * Two doors, for fixtures only; nothing in the runtime waits on them.
 *  - nova_fn_mutex_waiter_count(m): the length of the lock queue.
 *  - nova_fn_mutex_door_count(m): the number of door records registered.
 *  - nova_fn_mutex_wait_queued(m, n): park the calling fiber until the
 *    queue holds at least n waiters, or the fiber's cancel is observable
 *    (-1). The queue is the runtime event the
 *    fixture orders its steps by; a spin on the count is not a substitute
 *    (under a loaded runner it runs out before the waiter is queued).
 * The door list hangs off the mutex and is guarded by m->mu, the lock the
 * enqueue path already holds: _nova_test_mutex_door_notify() runs under it
 * when lock() queues a waiter, so a door registered before the enqueue is
 * woken by it and one registered after it sees the count on entry. A door
 * waiter woken by anything but the enqueue finds the count short and parks
 * again; an observable cancel ends its wait with -1. */

typedef struct NovaTestMutexDoor {
    int                        n;      /* wake me at this queue length */
    mco_coro*                  co;     /* the parked fixture fiber */
    int                        fired;  /* the queue reached n: the wait's end */
    struct NovaTestMutexDoor*  next;
} NovaTestMutexDoor;

/* Called by lock() with m->mu held, right after a waiter is queued. The
 * door stays on the list until its own fiber takes m->mu to remove it, so
 * under this lock `co` names a fiber still parked in wait_queued(). */
static inline void _nova_test_mutex_door_notify(Nova_Mutex* m) {
    if (!m->_test_door) return;
    int count = 0;
    for (NovaMutexWaiter* it = m->head; it; it = it->next) count++;
    /* The waker goes straight from here into its park, and the park is
     * what releases m->mu: there is no unlock of its own to complete the
     * pair after. The wake takes the pair all the same (one wake function
     * under a lock in this file) and is completed at once, in the order
     * the base had. Fixtures only. */
    NOVA_DWAKE(dw);
    for (NovaTestMutexDoor* d = m->_test_door; d; d = d->next)
        if (count >= d->n) {
            /* The flag is the door's readiness for nova_gopark, whose
             * predicate runs before the park releases this lock. */
            __atomic_store_n(&d->fired, 1, __ATOMIC_RELEASE);
            _nova_dwake_add(&dw, d->co);
        }
    _nova_dwake_flush(&dw);
}

/* The number of waiters queued on the mutex. A fixture checks with it that
 * a queue is empty afterwards. */
static inline nova_int nova_fn_mutex_waiter_count(Nova_Mutex* m) {
    nova_int n = 0;
    nova_park_mutex_lock(&m->mu);
    for (NovaMutexWaiter* it = m->head; it; it = it->next) n++;
    nova_park_mutex_unlock(&m->mu);
    return n;
}

typedef struct {
    Nova_Mutex*          m;
    int                  n;
    int                  mark;   /* wait mark, taken at entry */
    NovaTestMutexDoor*   door;   /* the record this wait linked */
} NovaTestMutexDoorWait;

/* The queue length. The caller holds m->mu: the list is walked under the
 * same lock the enqueue and the dequeue take. */
static inline int _nova_test_mutex_queue_len(Nova_Mutex* m) {
    int count = 0;
    for (NovaMutexWaiter* it = m->head; it; it = it->next) count++;
    return count;
}

/* The cancel of the door wait is observable: same rule as any sync wait. */
static nova_bool _nova_test_mutex_door_cancel_ready(NovaTestMutexDoorWait* w) {
    if (nova_sync_cancel_scope()) return true;
    return nova_cancel_mask_load(mco_running()) == 0 &&
           nova_sched_wait_interrupted(_nova_active_scope, _nova_active_slot, w->mark);
}

/* Ends the wait: the enqueue reached the door's count, or the count is
 * short and the fiber's cancel is observable.
 *
 * The wait registry commits a fiber to its park through this predicate
 * (nova_gopark) BEFORE the scheduler releases m->mu: the predicate runs
 * with that lock held by its own fiber, so it must not take it. It reads
 * the door's flag, not the queue: _nova_test_mutex_door_notify() sets the
 * flag under m->mu in the same pass that wakes the door. The count itself
 * is read under m->mu only -- before the first park and after the last
 * one. */
static nova_bool _nova_test_mutex_door_ready(void* p) {
    NovaTestMutexDoorWait* w = (NovaTestMutexDoorWait*)p;
    return __atomic_load_n(&w->door->fired, __ATOMIC_ACQUIRE) ||
           _nova_test_mutex_door_cancel_ready(w);
}

/* Remove the door record under m->mu (it is linked exactly once). */
static void _nova_test_mutex_door_unlink(Nova_Mutex* m, NovaTestMutexDoor* door) {
    NovaTestMutexDoor** pp = &m->_test_door;
    while (*pp && *pp != door) pp = &(*pp)->next;
    if (*pp) *pp = door->next;
}

/* Returns the queue length that ended the wait, or -1 when the fiber's
 * cancel ended it (its scope cancelled, or the deadline of a block the
 * wait is written directly in fired). The door record is unlinked before
 * either return, and the fiber is never left parked on a cancel it can
 * observe: after every wake the count is read again under m->mu; a short
 * count with nothing to observe parks again, a short count with an
 * observable cancel returns -1. */
static inline nova_int nova_fn_mutex_wait_queued(Nova_Mutex* m, nova_int n) {
    if (!m) return 0;
    if (_nova_active_slot < 0 || !mco_running()) return nova_fn_mutex_waiter_count(m);
    NovaFiberQueue* scope = _nova_active_scope;
    int slot = _nova_active_slot;
    NovaTestMutexDoorWait wait = { m, (int)n, 0, NULL };
    wait.mark = nova_sched_wait_mark(scope, slot);
    NovaTestMutexDoor door = { (int)n, mco_running(), 0, NULL };
    wait.door = &door;
    nova_park_mutex_lock(&m->mu);
    door.next = m->_test_door;
    m->_test_door = &door;
    for (;;) {
        /* The door already satisfied (n <= queue) returns without parking:
         * the same test the notify runs under this lock. A count reached
         * while nobody waited is seen here, on entry. */
        if (_nova_test_mutex_door_cancel_ready(&wait)) break;   /* -1 below */
        /* The door already satisfied (n <= queue) returns without parking:
         * the same test the notify runs under this lock. A count reached
         * while nobody waited is seen here, on entry. */
        if (__atomic_load_n(&door.fired, __ATOMIC_ACQUIRE) ||
            _nova_test_mutex_queue_len(m) >= (int)n) {
            door.fired = 1;
            break;
        }
        /* Count read and park share m->mu: the enqueue that wakes the door
         * runs under the same lock, so no enqueue slips between them. The
         * park releases the lock. */
        nova_sched_park_with_unlock_or_ready(scope, slot,
                                             _nova_handoff_unlock_mu, &m->mu,
                                             _nova_test_mutex_door_ready, &wait);
        nova_park_mutex_lock(&m->mu);
    }
    int count = _nova_test_mutex_queue_len(m);
    int fired = door.fired;
    _nova_test_mutex_door_unlink(m, &door);
    nova_park_mutex_unlock(&m->mu);
    if (fired) return count;
    /* -1: the cancel is delivered where the fiber next suspends. */
    return -1;
}

/* The number of door records registered on the mutex. */
static inline nova_int nova_fn_mutex_door_count(Nova_Mutex* m) {
    if (!m) return 0;
    nova_int n = 0;
    nova_park_mutex_lock(&m->mu);
    for (NovaTestMutexDoor* d = m->_test_door; d; d = d->next) n++;
    nova_park_mutex_unlock(&m->mu);
    return n;
}

/* ── Test door (the state word of the Mutex; Vela X3) ──────────────────
 *
 * The second window of the word protocol. A slow-path locker that failed
 * its try under m->mu publishes WAITING and then looks at the word again;
 * the window between the try and the publish has no runtime event a
 * fixture could order its steps by (the holder's release is one
 * instruction on another thread). The door stands in it: the next slow
 * locker of `m` stops under m->mu, right after the failed try and before
 * the publish, and HOLDS ITS THREAD there until
 * nova_fn_mutex_wait_door_release() (10 s at most). A fixture lets the
 * owner release in that hold, then lets the locker go: it must not park
 * on the free mutex. Matches one mutex by address, fires once per arming;
 * unarmed costs one acquire load, on the slow path only. Hold a fiber that
 * runs on its own thread (the supervised body): a held worker starves
 * every fiber of its queue. Fixtures only. */

#define NOVA_MUTEX_WAIT_DOOR_OFF      0
#define NOVA_MUTEX_WAIT_DOOR_ARMED    1
#define NOVA_MUTEX_WAIT_DOOR_HELD     2
#define NOVA_MUTEX_WAIT_DOOR_RELEASED 3

typedef struct {
    void* res;       /* the mutex whose word the stopped locker is waiting for */
    int   state;     /* NOVA_MUTEX_WAIT_DOOR_* */
    int   releases;  /* bumped by the release */
} NovaMutexWaitDoor;

static NovaMutexWaitDoor _nova_mutex_wait_door = { NULL, NOVA_MUTEX_WAIT_DOOR_OFF, 0 };

/* Under m->mu, after the try failed and before the publish. Inert unless
 * armed for this mutex. Holds the thread. */
static inline void _nova_mutex_wait_door_check(Nova_Mutex* m) {
    if (__atomic_load_n(&_nova_mutex_wait_door.state, __ATOMIC_ACQUIRE) !=
        NOVA_MUTEX_WAIT_DOOR_ARMED) return;
    if (_nova_mutex_wait_door.res != m) return;
    /* Once HELD is visible the controller can release immediately.
     * Snapshot first so that release cannot become our starting value. */
    int releases = __atomic_load_n(&_nova_mutex_wait_door.releases, __ATOMIC_ACQUIRE);
    int expected = NOVA_MUTEX_WAIT_DOOR_ARMED;
    if (!__atomic_compare_exchange_n(&_nova_mutex_wait_door.state, &expected,
                                     NOVA_MUTEX_WAIT_DOOR_HELD, false,
                                     __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) return;
    int64_t ticks = NOVA_TEST_DOOR_TICKS(10 * 1000 * 1000 * 1000LL);
    for (int64_t waited = 0; waited < ticks; waited++) {
        if (__atomic_load_n(&_nova_mutex_wait_door.releases, __ATOMIC_ACQUIRE) != releases) break;
        _nova_os_thread_sleep_ns(NOVA_TEST_DOOR_TICK_NS);
    }
    /* Stays HELD: the locker went on to its publish and its look. */
}

/* The door's state (NOVA_MUTEX_WAIT_DOOR_*). */
static inline nova_int nova_fn_mutex_wait_door_peek(void) {
    return __atomic_load_n(&_nova_mutex_wait_door.state, __ATOMIC_ACQUIRE);
}

/* The state word of `m` as it stands (NOVA_MUTEX_LOCKED | NOVA_MUTEX_WAITING).
 * A fixture reads it to order a step by the word itself: "the release has
 * subtracted LOCKED" is an event no other door reports. */
static inline nova_int nova_fn_mutex_state_peek(Nova_Mutex* m) {
    return __atomic_load_n(&m->st, __ATOMIC_ACQUIRE);
}

/* Arm for the next slow-path locker of `m`: its stop before the publish. */
static inline nova_unit nova_fn_mutex_wait_door_arm(Nova_Mutex* res) {
    _nova_mutex_wait_door.res = res;
    __atomic_store_n(&_nova_mutex_wait_door.state, NOVA_MUTEX_WAIT_DOOR_ARMED,
                     __ATOMIC_RELEASE);
    return NOVA_UNIT;
}

/* Let the stopped locker go. A door no locker came for is closed by this
 * too: RELEASED without HELD. */
static inline nova_unit nova_fn_mutex_wait_door_release(void) {
    /* Close admission first. If the holder won the CAS, its snapshot
     * already precedes the increment; otherwise nobody can enter. */
    int expected = NOVA_MUTEX_WAIT_DOOR_ARMED;
    __atomic_compare_exchange_n(&_nova_mutex_wait_door.state, &expected,
                                NOVA_MUTEX_WAIT_DOOR_RELEASED, false,
                                __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE);
    __atomic_fetch_add(&_nova_mutex_wait_door.releases, 1, __ATOMIC_ACQ_REL);
    return NOVA_UNIT;
}

/* ── Mutex timer callback (fires when lock_for timeout expires) ─
 * Defined after Nova_Mutex so we can use it by name (forward-compat: we used
 * void* in NovaMutexTLFHandle.mutex, so no circular-struct issue). */

static void _nova_mutex_tlf_timer_cb(uv_timer_t* h) {
    NovaMutexTLFHandle* handle = (NovaMutexTLFHandle*)h->data;
    Nova_Mutex* m = (Nova_Mutex*)handle->mutex;
    NOVA_DWAKE(dw);
    nova_park_mutex_lock(&m->mu);
    NovaMutexWaiter* w = (NovaMutexWaiter*)handle->waiter;
    if (w != NULL) {
        /* The timer won: it unlinks the record under m->mu and writes the
         * outcome before the wake, so unlock() finds nothing to hand over. */
        handle->waiter = NULL;
        _nova_mutex_handoff_unlink(m, w, &dw);
        _nova_mutex_waiting_clear(m);
        _nova_node_wake(&w->node, NOVA_WAIT_TIMED_OUT, &dw);
    }
    /* Else: unlock() or the waiter's cancel already retired the handle;
     * this timer fires as a no-op. */
    NOVA_DWAKE_EXIT(m, &dw, nova_park_mutex_unlock(&m->mu));
    uv_close((uv_handle_t*)h, _nova_mutex_tlf_close_cb);
}

static inline Nova_Mutex* Nova_Mutex_static_new(void) {
    /* Plan 103.3: uncollectable to prevent GC race under M:N on Windows
     * (Boehm may miss the mutex pointer on main thread's stack during
     * worker materialization, causing premature collection). */
    Nova_Mutex* m = (Nova_Mutex*)nova_alloc_uncollectable(sizeof(Nova_Mutex));
    nova_park_mutex_init(&m->mu);
    __atomic_store_n(&m->st, 0, __ATOMIC_RELAXED);
    m->unfair  = false;
    m->head   = NULL;
    m->tail   = NULL;
    m->starving = false;
    m->_test_door = NULL;
    return m;
}

/* Plan 103.3: unfair opt-in constructor. Same layout; LIFO pop in unlock(). */
static inline Nova_Mutex* Nova_Mutex_static_new_unfair(void) {
    Nova_Mutex* m = Nova_Mutex_static_new();
    m->unfair = true;
    return m;
}

static inline nova_int Nova_Mutex_method_ptr_as_int(Nova_Mutex* obj) {
    return (nova_int)(uintptr_t)obj;
}

static inline nova_bool Nova_Mutex_method_try_lock_raw(Nova_Mutex* m) {
    int32_t expected = 0;
    return __atomic_compare_exchange_n(&m->st, &expected, NOVA_MUTEX_LOCKED, false,
                                       __ATOMIC_ACQUIRE, __ATOMIC_RELAXED);
}

/* One attempt on the word: 0 -> LOCKED. */
static inline nova_bool _nova_mutex_try_take(Nova_Mutex* m) {
    int32_t expected = 0;
    return __atomic_compare_exchange_n(&m->st, &expected, NOVA_MUTEX_LOCKED, false,
                                       __ATOMIC_ACQUIRE, __ATOMIC_RELAXED);
}

/* The acquisition past the first attempt of lock() / lock_for(): the word
 * was taken. Returns true: the caller owns the mutex. False: `nanos` passed
 * (negative: no deadline) and the caller does not. A fiber queues and parks
 * (the park releases m->mu -- rule В3); an OS thread queues and sleeps on
 * its record. A cancel ends the wait here: the caller throws CANCEL.
 *
 *   1. Rule В4: NOVA_MUTEX_SPIN_ATTEMPTS tries on the word, then the queue.
 *   2. Under m->mu, once more: the owner may have released while the queue
 *      lock was being taken.
 *   3. Publish WAITING, THEN look at the word again -- the one order that
 *      cannot miss a release. A release's subtract that ran before the
 *      publish found no waiter and wakes nobody, but it has already cleared
 *      LOCKED, and the look after the publish sees a free mutex and takes
 *      it -- only while the queue is empty (the word's WAITING is then this
 *      caller's own). A subtract that runs after the publish finds WAITING
 *      and hands the mutex over under m->mu, which this waiter holds until
 *      its park has switched out. With a queued waiter the free word is
 *      the head's: this caller queues behind it.
 *   4. Queue, and return only with the handoff: the record left the list
 *      (the release took it and left LOCKED set for this caller) or the
 *      timer took it. A bare wake finds the record linked and parks again.
 *      A dequeued waiter owns the mutex; its guard releases it on the later
 *      CANCEL unwind. */
static inline nova_bool _nova_mutex_acquire_slow(Nova_Mutex* m, int64_t nanos) {
    if (_nova_sync_may_spin()) {
        for (int attempt = 0; attempt < NOVA_MUTEX_SPIN_ATTEMPTS; attempt++) {
            if (!(__atomic_load_n(&m->st, __ATOMIC_RELAXED) & NOVA_MUTEX_LOCKED) &&
                _nova_mutex_try_take(m)) return true;
            _nova_sync_spin_pause();
        }
    }
    int64_t deadline = nanos < 0 ? -1 : time_monotonic_ns() + nanos;
    NovaMutexWaiter w;
    _nova_node_init(&w.node);
    w.next        = NULL;
    w.prev        = NULL;
    w.enqueued_ns = m->unfair ? time_monotonic_ns() : 0;
    w.tlf_handle  = NULL;
    for (;;) {
        nova_park_mutex_lock(&m->mu);
        if (_nova_mutex_try_take(m)) {
            nova_park_mutex_unlock(&m->mu);
            return true;
        }
        if (nanos >= 0 && time_monotonic_ns() >= deadline) {
            nova_park_mutex_unlock(&m->mu);
            return false;
        }
        /* Test door: stopped between the try and the publish. */
        _nova_mutex_wait_door_check(m);
        __atomic_fetch_or(&m->st, NOVA_MUTEX_WAITING, __ATOMIC_ACQ_REL);
        /* The look after the publish. A free word is this caller's to take
         * ONLY when nobody is queued: WAITING is published under m->mu in
         * the same critical section that links the record, so an empty
         * queue here means the bit is this caller's own, and the release
         * that cleared LOCKED saw no waiter and wakes nobody.
         *
         * With a queued waiter a free word means something else: a release
         * has subtracted LOCKED (sync_primitives.h, the release -- one
         * instruction outside m->mu) and is on its way to m->mu to hand the
         * mutex to the head of the queue. That mutex is the head's. A
         * second taker here would own it together with the head -- two
         * owners, and the second unlock() of the two finds a free word
         * (registry 221.1, the entry "Mutex.unlock() called on an unlocked
         * mutex"; carrier: mutex_handoff_not_barged.nv). */
        if (m->head == NULL &&
            !(__atomic_load_n(&m->st, __ATOMIC_SEQ_CST) & NOVA_MUTEX_LOCKED)) {
            __atomic_fetch_or(&m->st, NOVA_MUTEX_LOCKED, __ATOMIC_ACQ_REL);
            _nova_mutex_waiting_clear(m);
            nova_park_mutex_unlock(&m->mu);
            return true;
        }
        w.next = NULL;
        w.prev = m->tail;
        if (m->tail) m->tail->next = &w;
        else         m->head = &w;
        m->tail = &w;
        _nova_test_mutex_door_notify(m);
        if (nanos > 0 && _nova_node_fiber(&w.node)) {
            uint64_t delay_ms = (uint64_t)((nanos + 999999LL) / 1000000LL);
            if (delay_ms == 0) delay_ms = 1;

            /* Allocate timer state on heap (libuv owns until close_cb). */
            NovaMutexTLFHandle* handle = (NovaMutexTLFHandle*)malloc(sizeof(NovaMutexTLFHandle));
            if (!handle) {
                _nova_mutex_handoff_unlink(m, &w, NULL);
                _nova_mutex_waiting_clear(m);
                nova_park_mutex_unlock(&m->mu);
                fprintf(stderr, "nova: Mutex.lock_for: malloc failed\n");
                abort();
            }
            handle->mutex      = (void*)m;
            handle->waiter     = &w;
            handle->timer.data = handle;
            w.tlf_handle       = handle;

            /* Start timer (safe to call under mu -- doesn't block). A timer
             * that cannot start ends the wait here, like its expiry would. */
            int rc = uv_timer_init(nova_current_loop(), &handle->timer);
            if (rc != 0) {
                handle->waiter = NULL;
                w.tlf_handle = NULL;
                _nova_mutex_handoff_unlink(m, &w, NULL);
                _nova_mutex_waiting_clear(m);
                nova_park_mutex_unlock(&m->mu);
                free(handle);
                return false;
            }
            rc = nova_timer_start_rel(&handle->timer, _nova_mutex_tlf_timer_cb, delay_ms);
            if (rc != 0) {
                handle->waiter = NULL;
                w.tlf_handle = NULL;
                _nova_mutex_handoff_unlink(m, &w, NULL);
                _nova_mutex_waiting_clear(m);
                nova_park_mutex_unlock(&m->mu);
                uv_close((uv_handle_t*)&handle->timer, _nova_mutex_tlf_close_cb);
                return false;
            }
        }

        /* Park atomically with mu release. */
        /* [registry 221.1 masked-cancel handoff] Return only with the handoff or with the timer. */
        {
            NovaSyncHandoff _h = { m, &w, &m->mu, _nova_mutex_handoff_linked,
                                   _nova_mutex_handoff_unlink, _nova_mutex_handoff_retire_and_clear,
                                   w.node.scope, w.node.slot, 0, &w.node.outcome };
            if (!_nova_wait_handoff(&_h, &w.node, nanos)) nova_sync_throw_wait_cancel(&_h);
        }
        /* Resumed: the record left the queue. Untimed, only the release
         * takes it, and it left the mutex locked for this caller. */
        break;
    }
    /* The unfair lock's fairness (Go sync/mutex.go, lockSlow): a waiter
     * that got the lock after the threshold turns starvation mode on; from
     * now on unlock() hands over in arrival order. */
    if (m->unfair && time_monotonic_ns() - w.enqueued_ns >= NOVA_MUTEX_STARVATION_NS) {
        nova_park_mutex_lock(&m->mu);
        m->starving = true;
        nova_park_mutex_unlock(&m->mu);
    }
    /* The outcome is the word the unlinking side wrote. */
    return _nova_node_outcome(&w.node) == NOVA_WAIT_GRANTED;
}

/* Plan 103.9 (D174): Nova_Mutex_method_lock now returns Nova_MutexGuard* (V2 guard API).
 * Guard types pre-declared at the TOP of this file (forward declarations); full
 * typedefs appear in the Plan 103.9 section near the end.
 * Old callers that discard the return value (`Nova_Mutex_method_lock(mu);`) still
 * compile in C (ignoring a pointer return is valid — same as returning void*). */
static inline Nova_MutexGuard* Nova_Mutex_method_lock__sret(Nova_Mutex* m, Nova_MutexGuard* _out) {
    /* The fast path: one CAS on the word, nobody else at the mutex. */
    if (!_nova_mutex_try_take(m)) _nova_mutex_acquire_slow(m, -1);
    /* The guard is the mutex's address and nothing else. */
    _out->ptr = (nova_int)(uintptr_t)m;
    return _out;
}

/* Plan 103.9 (D174): the guard-returning lock for a caller whose guard may
 * outlive the call. Same acquisition; the guard is a heap record. A caller
 * that consumes its guard inside its own frame calls the __sret variant and
 * lends a stack slot instead (D488 rule 1: a value that does not escape its
 * frame lives in it). */
static inline Nova_MutexGuard* Nova_Mutex_method_lock(Nova_Mutex* m) {
    Nova_MutexGuard* _g = (Nova_MutexGuard*)nova_alloc(sizeof(Nova_MutexGuard));
    return Nova_Mutex_method_lock__sret(m, _g);
}

/* Plan 103.3: lock_for(Duration) — attempt to acquire within timeout.
 * Returns true if acquired, false if timeout expired.
 * Timeout <= 0: behaves as try_lock() (non-blocking).
 * Fiber path: arms a libuv timer; parks until lock acquired or timer fires.
 * A caller that is not a fiber waits the same deadline on its own record. */
static inline nova_bool Nova_Mutex_method_lock_for_raw(Nova_Mutex* m,
                                                        void* timeout) {
    /* timeout is Nova_Duration* — void* avoids include-order dep;
     * first field is int64_t nanos. */
    int64_t nanos = *(int64_t*)timeout;
    if (nanos <= 0) return Nova_Mutex_method_try_lock_raw(m);

    /* Fast path: one CAS on the word, before any timer work. */
    if (_nova_mutex_try_take(m)) return true;
    return _nova_mutex_acquire_slow(m, nanos);
}

/* Plan 103.3: is_locked() — best-effort observability. NOT for CAS. */
static inline nova_bool Nova_Mutex_method_is_locked(const Nova_Mutex* m) {
    /* Relaxed load suffices for best-effort check (plan D169 §3). */
    return (nova_bool)(__atomic_load_n((const int32_t*)&m->st, __ATOMIC_RELAXED) &
                       NOVA_MUTEX_LOCKED);
}

static inline nova_unit Nova_Mutex_method_unlock(Nova_Mutex* m) {
    /* The fast path: one locked instruction, the whole release when nobody
     * queues. Plan 103.3: the unlocked mutex is caught on the way (fires in
     * Dev AND Release -- same pattern as Nova_Once_method_done). */
    int32_t old = __atomic_fetch_add(&m->st, -(int32_t)NOVA_MUTEX_LOCKED, __ATOMIC_ACQ_REL);
    if (!(old & NOVA_MUTEX_LOCKED)) {
        __atomic_fetch_add(&m->st, NOVA_MUTEX_LOCKED, __ATOMIC_ACQ_REL);
        Nova_Fail_fail(nova_str_from_cstr("Mutex.unlock() called on an unlocked mutex"));
        nova_throw(nova_str_from_cstr("Mutex.unlock() called on an unlocked mutex"));
    }
    if (!(old & NOVA_MUTEX_WAITING)) return NOVA_UNIT;
    nova_park_mutex_lock(&m->mu);
    /* Hand the lock to one waiter. Starvation mode: arrival order (FIFO)
     * until the queue runs empty (Go sync/mutex.go unlockSlow: the last
     * waiter takes the flag with it). Unfair otherwise: LIFO (pop from
     * tail). Fair: FIFO (pop from head). */
    if (m->head) {
        NovaMutexWaiter* w;
        if (m->starving || !m->unfair) {
            w = m->head;
            m->head = w->next;
            if (m->head) m->head->prev = NULL;
            else {
                m->tail = NULL;
                m->starving = false;
            }
        } else {
            w = m->tail;
            m->tail = w->prev;
            if (m->tail) m->tail->next = NULL;
            else         m->head = NULL;
        }
        /* Plan 103.3: nullify handle->waiter before the wake so timer_cb
         * becomes a no-op. */
        /* Transfer lock ownership: LOCKED is set again and stays set. An
         * arrival cannot barge: its CAS needs the word at 0, and WAITING is
         * still set. The record is unlinked and the outcome written under
         * m->mu; the waiter's wake is won under the same lock and dispatched
         * after its release. */
        NOVA_DWAKE(dw);
        __atomic_fetch_or(&m->st, NOVA_MUTEX_LOCKED, __ATOMIC_ACQ_REL);
        if (w->tlf_handle) w->tlf_handle->waiter = NULL;
        _nova_node_wake(&w->node, NOVA_WAIT_GRANTED, &dw);
        _nova_mutex_waiting_clear(m);
        NOVA_DWAKE_EXIT(m, &dw, nova_park_mutex_unlock(&m->mu));
    } else {
        /* Cannot be: WAITING is set only while a record is linked, and the
         * last one to leave clears it here under this lock. Kept for the
         * word to mean what it says. */
        _nova_mutex_waiting_clear(m);
        nova_park_mutex_unlock(&m->mu);
    }
    return NOVA_UNIT;
}

/* ── Plan 103.3: RwLock TLF handle ────────────────────────────────── */

typedef struct NovaRwLockTLFHandle {
    uv_timer_t  timer;
    void*       rwlock;     /* Nova_RwLock* — forward-compatible */
    void*       waiter;     /* NovaRwLockWaiter* or NULL */
    bool        is_writer;
} NovaRwLockTLFHandle;

static void _nova_rwlock_tlf_close_cb(uv_handle_t* h) { free(h->data); }

/* ── Plan 103.3: RwLock waiter ─────────────────────────────────────── */

typedef struct NovaRwLockWaiter {
    NovaWaitNode                node;   /* who waits, and the one outcome word */
    struct NovaRwLockWaiter*    next;
    struct NovaRwLockWaiter*    prev;
    /* The read_for() / write_for() timer. NULL for an untimed waiter and
     * for a thread waiter. */
    NovaRwLockTLFHandle*        tlf_handle;
} NovaRwLockWaiter;

/* ── Plan 103.3: RwLock ────────────────────────────────────────────── */

/* Fiber-aware reader-writer lock.
 *
 * Default: writer-priority (prevents writer starvation in read-heavy workloads).
 *   read(): if write_locked OR (write_waiting AND !reader_priority) → park.
 *   write(): set write_waiting=true, park until !write_locked AND reader_count==0.
 *
 * reader_priority opt-in (new_reader_priority()): new readers bypass the
 *   write_waiting gate — writers may starve if readers arrive continuously.
 *
 * read_unlock/write_unlock: unconditional invariant check (Plan 103.3 pattern). */
typedef struct {
    nova_park_mutex_t        mu;
    int                 reader_count;   /* # active readers */
    bool                write_locked;   /* true while a writer holds the lock */
    bool                write_waiting;  /* >=1 writer queued (writer-priority gate) */
    bool                reader_priority;/* bypass write_waiting gate on read() */
    NovaRwLockWaiter*   reader_head;
    NovaRwLockWaiter*   reader_tail;
    NovaRwLockWaiter*   writer_head;
    NovaRwLockWaiter*   writer_tail;
} Nova_RwLock;

/* Forward-declare timer callback (defined after Nova_RwLock). */
static void _nova_rwlock_tlf_timer_cb(uv_timer_t* h);

static inline Nova_RwLock* Nova_RwLock_static_new(void) {
    /* Plan 103.3: uncollectable — same GC-race fix as Nova_Mutex/Nova_ReentrantMutex. */
    Nova_RwLock* rw = (Nova_RwLock*)nova_alloc_uncollectable(sizeof(Nova_RwLock));
    nova_park_mutex_init(&rw->mu);
    rw->reader_count   = 0;
    rw->write_locked   = false;
    rw->write_waiting  = false;
    rw->reader_priority = false;
    rw->reader_head = rw->reader_tail = NULL;
    rw->writer_head = rw->writer_tail = NULL;
    return rw;
}

static inline Nova_RwLock* Nova_RwLock_static_new_reader_priority(void) {
    Nova_RwLock* rw = Nova_RwLock_static_new();
    rw->reader_priority = true;
    return rw;
}

/* Internal: admit every queued reader. Called under mu (write_unlock, or
 * the leave of the last queued writer). Each record is unlinked and the
 * outcome written here, under rw->mu, and the waiter is woken by pointer
 * under the same lock. */
static inline void _nova_rwlock_wake_readers(Nova_RwLock* rw, NovaDWake* dw) {
    NovaRwLockWaiter* cur = rw->reader_head;
    rw->reader_head = rw->reader_tail = NULL;
    while (cur) {
        NovaRwLockWaiter* next = cur->next;
        cur->next = cur->prev = NULL;
        rw->reader_count++;
        if (cur->tlf_handle) cur->tlf_handle->waiter = NULL;
        _nova_node_wake(&cur->node, NOVA_WAIT_GRANTED, dw);
        cur = next;
    }
}

/* Internal: hand the write lock to the first queued writer. Called under
 * mu. A record whose wait already ended (its outcome is not PENDING) is
 * dropped from the queue and skipped. */
static inline void _nova_rwlock_wake_one_writer(Nova_RwLock* rw, NovaDWake* dw) {
    while (rw->writer_head) {
        NovaRwLockWaiter* w = rw->writer_head;
        rw->writer_head = w->next;
        if (rw->writer_head) rw->writer_head->prev = NULL;
        else                 rw->writer_tail = NULL;
        w->next = w->prev = NULL;
        if (_nova_node_outcome(&w->node) != NOVA_WAIT_PENDING) continue;
        /* Transfer write ownership. */
        rw->write_locked  = true;
        rw->write_waiting = (rw->writer_head != NULL);
        if (w->tlf_handle) w->tlf_handle->waiter = NULL;
        _nova_node_wake(&w->node, NOVA_WAIT_GRANTED, dw);
        return;
    }
    /* No active writer waiters. */
    rw->write_waiting = false;
}

/* Helper: link a timed waiter into its queue and, for a fiber, start its
 * timer. Called under rw->mu with the lock still held by the caller. A
 * thread waiter keeps its deadline on its own sleep. Returns false when
 * the timer could not be started: the record is then unlinked again. */
static inline bool _nova_rwlock_start_timed_waiter(
    Nova_RwLock* rw, NovaRwLockWaiter* w,
    NovaRwLockWaiter** head, NovaRwLockWaiter** tail,
    uint64_t delay_ms, bool is_writer) {
    w->next = NULL;
    w->prev = *tail;
    if (*tail) (*tail)->next = w;
    else       *head = w;
    *tail = w;
    if (!_nova_node_fiber(&w->node)) return true;

    int rc = 0;
    NovaRwLockTLFHandle* handle = (NovaRwLockTLFHandle*)malloc(sizeof(NovaRwLockTLFHandle));
    if (!handle) goto fail;
    handle->rwlock     = (void*)rw;
    handle->waiter     = w;
    handle->is_writer  = is_writer;
    handle->timer.data = handle;
    w->tlf_handle = handle;

    rc = uv_timer_init(nova_current_loop(), &handle->timer);
    if (rc != 0) { free(handle); w->tlf_handle = NULL; goto fail; }
    rc = nova_timer_start_rel(&handle->timer, _nova_rwlock_tlf_timer_cb, delay_ms);
    if (rc != 0) {
        uv_close((uv_handle_t*)&handle->timer, _nova_rwlock_tlf_close_cb);
        w->tlf_handle = NULL;
        goto fail;
    }
    return true;
fail:
    if (w->prev) w->prev->next = NULL; else *head = NULL;
    *tail = w->prev;
    return false;
}

/* Plan 103.9: Nova_RwLock_method_read returns Nova_ReadGuard* (V2 guard API).
 * Old callers discarding the result still compile — C ignores non-void returns. */
NOVA_HANDOFF_LIST_FN(Nova_RwLock, NovaRwLockWaiter, reader_head, reader_tail, rwlock_reader)
NOVA_HANDOFF_LIST_FN(Nova_RwLock, NovaRwLockWaiter, writer_head, writer_tail, rwlock_writer)

/* A writer that leaves the queue WITHOUT the lock (cancel, timeout) leaves
 * the write_waiting gate it raised on entry: read() blocks on that flag
 * alone. With no writer left the gate is gone, and the readers it held
 * back must go -- nobody else wakes them: _nova_rwlock_wake_readers is
 * called from write_unlock() only, and a cancelled or timed-out writer
 * never unlocks. Under rw->mu. */
static void _nova_rwlock_writer_queue_emptied(Nova_RwLock* rw, NovaDWake* dw) {
    if (rw->writer_head) return;
    rw->write_waiting = false;
    if (!rw->write_locked) _nova_rwlock_wake_readers(rw, dw);
}

/* A cancelled writer unlinks its own record; the rollback of the gate is
 * part of that leave. Under rw->mu. */
static void _nova_rwlock_writer_cancel_unlink(void* res, void* w, NovaDWake* dw) {
    _nova_rwlock_writer_handoff_unlink(res, w, dw);
    _nova_rwlock_writer_queue_emptied((Nova_RwLock*)res, dw);
}

static inline Nova_ReadGuard* Nova_RwLock_method_read(Nova_RwLock* rw) {
    nova_park_mutex_lock(&rw->mu);
    bool block = rw->write_locked || (!rw->reader_priority && rw->write_waiting);
    if (block) {
        /* Queue as a reader (fiber or OS thread) and wait for the grant:
         * the leave of a writer unlinks the record under rw->mu. */
        NovaRwLockWaiter w = { .node = { 0 }, .next=NULL, .prev=rw->reader_tail,
                                .tlf_handle=NULL };
        _nova_node_init(&w.node);
        if (rw->reader_tail) rw->reader_tail->next = &w;
        else                 rw->reader_head = &w;
        rw->reader_tail = &w;
        /* [registry 221.1 masked-cancel handoff] Return only with the read grant: a dequeued waiter holds a read
         * count and its guard releases it on the later CANCEL unwind. */
        {
            NovaSyncHandoff _h = { rw, &w, &rw->mu, _nova_rwlock_reader_handoff_linked,
                                   _nova_rwlock_reader_handoff_unlink, NULL,
                                   w.node.scope, w.node.slot, 0, &w.node.outcome };
            if (!_nova_wait_handoff(&_h, &w.node, -1)) nova_sync_throw_wait_cancel(&_h);
        }
    } else {
        rw->reader_count++;
        nova_park_mutex_unlock(&rw->mu);
    }
    Nova_ReadGuard* _g = (Nova_ReadGuard*)nova_alloc(sizeof(Nova_ReadGuard));
    _g->ptr = (nova_int)(uintptr_t)rw;
    return _g;
}

static inline nova_int Nova_RwLock_method_ptr_as_int(Nova_RwLock* obj) {
    return (nova_int)(uintptr_t)obj;
}

static inline nova_bool Nova_RwLock_method_try_read_raw(Nova_RwLock* rw) {
    nova_park_mutex_lock(&rw->mu);
    if (!rw->write_locked && (rw->reader_priority || !rw->write_waiting)) {
        rw->reader_count++;
        nova_park_mutex_unlock(&rw->mu);
        return true;
    }
    nova_park_mutex_unlock(&rw->mu);
    return false;
}

static inline nova_bool Nova_RwLock_method_read_for_raw(Nova_RwLock* rw, void* timeout) {
    /* timeout is Nova_Duration* — void* avoids include-order dep. */
    int64_t tnanos = *(int64_t*)timeout;
    if (tnanos <= 0) return Nova_RwLock_method_try_read_raw(rw);
    nova_park_mutex_lock(&rw->mu);
    if (!rw->write_locked && (rw->reader_priority || !rw->write_waiting)) {
        rw->reader_count++;
        nova_park_mutex_unlock(&rw->mu);
        return true;
    }
    uint64_t delay_ms = (uint64_t)((tnanos + 999999LL) / 1000000LL);
    if (delay_ms == 0) delay_ms = 1;
    NovaRwLockWaiter w = { .node = { 0 }, .next=NULL, .prev=NULL, .tlf_handle=NULL };
    _nova_node_init(&w.node);
    /* A timer that cannot be started ends the wait here, like its expiry. */
    if (!_nova_rwlock_start_timed_waiter(rw, &w, &rw->reader_head, &rw->reader_tail,
                                         delay_ms, false)) {
        nova_park_mutex_unlock(&rw->mu);
        return false;
    }
        /* [registry 221.1 masked-cancel handoff] Return only with the read grant or with the timer. */
    {
        NovaSyncHandoff _h = { rw, &w, &rw->mu, _nova_rwlock_reader_handoff_linked,
                               _nova_rwlock_reader_handoff_unlink, _nova_rwlock_reader_handoff_retire,
                               w.node.scope, w.node.slot, 0, &w.node.outcome };
        if (!_nova_wait_handoff(&_h, &w.node, tnanos)) nova_sync_throw_wait_cancel(&_h);
    }
    return _nova_node_outcome(&w.node) == NOVA_WAIT_GRANTED;
}

static inline nova_unit Nova_RwLock_method_read_unlock(Nova_RwLock* rw) {
    nova_park_mutex_lock(&rw->mu);
    if (rw->reader_count <= 0 || rw->write_locked) {
        nova_park_mutex_unlock(&rw->mu);
        Nova_Fail_fail(nova_str_from_cstr("RwLock.read_unlock() called without a matching read()"));
        nova_throw(nova_str_from_cstr("RwLock.read_unlock() called without a matching read()"));
    }
    rw->reader_count--;
    if (rw->reader_count == 0 && rw->write_waiting) {
        NOVA_DWAKE(dw);
        _nova_rwlock_wake_one_writer(rw, &dw);
        NOVA_DWAKE_EXIT(rw, &dw, nova_park_mutex_unlock(&rw->mu));
    } else {
        nova_park_mutex_unlock(&rw->mu);
    }
    return NOVA_UNIT;
}

/* Plan 103.9: Nova_RwLock_method_write returns Nova_WriteGuard* (V2 guard API). */
static inline Nova_WriteGuard* Nova_RwLock_method_write(Nova_RwLock* rw) {
    nova_park_mutex_lock(&rw->mu);
    if (!rw->write_locked && rw->reader_count == 0) {
        rw->write_locked  = true;
        rw->write_waiting = (rw->writer_head != NULL);
        nova_park_mutex_unlock(&rw->mu);
    } else {
        /* Queue as a writer (fiber or OS thread) and wait for the grant. */
        rw->write_waiting = true;
        NovaRwLockWaiter w = { .node = { 0 }, .next=NULL, .prev=rw->writer_tail,
                                .tlf_handle=NULL };
        _nova_node_init(&w.node);
        if (rw->writer_tail) rw->writer_tail->next = &w;
        else                 rw->writer_head = &w;
        rw->writer_tail = &w;
        /* [registry 221.1 masked-cancel handoff] Return only with write ownership: a dequeued waiter owns the
         * write lock and its guard releases it on the later CANCEL unwind. */
        {
            NovaSyncHandoff _h = { rw, &w, &rw->mu, _nova_rwlock_writer_handoff_linked,
                                   _nova_rwlock_writer_cancel_unlink, NULL,
                                   w.node.scope, w.node.slot, 0, &w.node.outcome };
            if (!_nova_wait_handoff(&_h, &w.node, -1)) nova_sync_throw_wait_cancel(&_h);
        }
    }
    Nova_WriteGuard* _g = (Nova_WriteGuard*)nova_alloc(sizeof(Nova_WriteGuard));
    _g->ptr = (nova_int)(uintptr_t)rw;
    return _g;
}

static inline nova_bool Nova_RwLock_method_try_write_raw(Nova_RwLock* rw) {
    nova_park_mutex_lock(&rw->mu);
    if (!rw->write_locked && rw->reader_count == 0) {
        rw->write_locked  = true;
        rw->write_waiting = (rw->writer_head != NULL);
        nova_park_mutex_unlock(&rw->mu);
        return true;
    }
    nova_park_mutex_unlock(&rw->mu);
    return false;
}

static inline nova_bool Nova_RwLock_method_write_for_raw(Nova_RwLock* rw, void* timeout) {
    /* timeout is Nova_Duration* — void* avoids include-order dep. */
    int64_t tnanos = *(int64_t*)timeout;
    if (tnanos <= 0) return Nova_RwLock_method_try_write_raw(rw);
    nova_park_mutex_lock(&rw->mu);
    if (!rw->write_locked && rw->reader_count == 0) {
        rw->write_locked  = true;
        rw->write_waiting = (rw->writer_head != NULL);
        nova_park_mutex_unlock(&rw->mu);
        return true;
    }
    uint64_t delay_ms = (uint64_t)((tnanos + 999999LL) / 1000000LL);
    if (delay_ms == 0) delay_ms = 1;
    rw->write_waiting = true;
    NovaRwLockWaiter w = { .node = { 0 }, .next=NULL, .prev=NULL, .tlf_handle=NULL };
    _nova_node_init(&w.node);
    if (!_nova_rwlock_start_timed_waiter(rw, &w, &rw->writer_head, &rw->writer_tail,
                                         delay_ms, true)) {
        /* The gate this entry raised comes down with the entry: the
         * readers it held back are woken under rw->mu, dispatched after. */
        NOVA_DWAKE(dw);
        _nova_rwlock_writer_queue_emptied(rw, &dw);
        NOVA_DWAKE_EXIT(rw, &dw, nova_park_mutex_unlock(&rw->mu));
        return false;
    }
        /* [registry 221.1 masked-cancel handoff] Return only with write ownership or with the timer. */
    {
        NovaSyncHandoff _h = { rw, &w, &rw->mu, _nova_rwlock_writer_handoff_linked,
                               _nova_rwlock_writer_cancel_unlink, _nova_rwlock_writer_handoff_retire,
                               w.node.scope, w.node.slot, 0, &w.node.outcome };
        if (!_nova_wait_handoff(&_h, &w.node, tnanos)) nova_sync_throw_wait_cancel(&_h);
    }
    /* The timer and the cancel both roll the write_waiting gate back
     * under rw->mu; the outcome word says which one ended the wait. */
    return _nova_node_outcome(&w.node) == NOVA_WAIT_GRANTED;
}

static inline nova_unit Nova_RwLock_method_write_unlock(Nova_RwLock* rw) {
    nova_park_mutex_lock(&rw->mu);
    if (!rw->write_locked) {
        nova_park_mutex_unlock(&rw->mu);
        Nova_Fail_fail(nova_str_from_cstr("RwLock.write_unlock() called without a matching write()"));
        nova_throw(nova_str_from_cstr("RwLock.write_unlock() called without a matching write()"));
    }
    rw->write_locked = false;
    NOVA_DWAKE(dw);
    if (rw->writer_head) {
        /* Prefer next writer (writer-priority maintained). */
        _nova_rwlock_wake_one_writer(rw, &dw);
    } else {
        rw->write_waiting = false;
        /* Wake all parked readers. */
        _nova_rwlock_wake_readers(rw, &dw);
    }
    NOVA_DWAKE_EXIT(rw, &dw, nova_park_mutex_unlock(&rw->mu));
    return NOVA_UNIT;
}

/* Plan 103.3: reader_count() / is_write_locked() — best-effort observability. */
static inline nova_int Nova_RwLock_method_reader_count(const Nova_RwLock* rw) {
    return (nova_int)__atomic_load_n((const int*)&rw->reader_count, __ATOMIC_RELAXED);
}

static inline nova_bool Nova_RwLock_method_is_write_locked(const Nova_RwLock* rw) {
    return (nova_bool)__atomic_load_n((const bool*)&rw->write_locked, __ATOMIC_RELAXED);
}

/* RwLock TLF timer callback (defined after Nova_RwLock is complete). */
static void _nova_rwlock_tlf_timer_cb(uv_timer_t* h) {
    NovaRwLockTLFHandle* handle = (NovaRwLockTLFHandle*)h->data;
    Nova_RwLock* rw = (Nova_RwLock*)handle->rwlock;
    NOVA_DWAKE(dw);
    nova_park_mutex_lock(&rw->mu);
    NovaRwLockWaiter* w = (NovaRwLockWaiter*)handle->waiter;
    if (w != NULL) {
        /* The timer won: it unlinks the record under rw->mu and writes the
         * outcome before the wake, so no unlock() can hand over to it. A
         * writer that leaves rolls the write_waiting gate back. */
        handle->waiter = NULL;
        if (handle->is_writer) {
            _nova_rwlock_writer_handoff_unlink(rw, w, &dw);
            _nova_rwlock_writer_queue_emptied(rw, &dw);
        } else {
            _nova_rwlock_reader_handoff_unlink(rw, w, &dw);
        }
        _nova_node_wake(&w->node, NOVA_WAIT_TIMED_OUT, &dw);
    }
    /* Else: the grant or the waiter's cancel already retired the handle;
     * this timer fires as a no-op. */
    NOVA_DWAKE_EXIT(rw, &dw, nova_park_mutex_unlock(&rw->mu));
    uv_close((uv_handle_t*)h, _nova_rwlock_tlf_close_cb);
}

/* ── Plan 103.3: ReentrantMutex TLF handle ─────────────────────────── */

typedef struct NovaReMutexTLFHandle {
    uv_timer_t  timer;
    void*       relock;   /* Nova_ReentrantMutex* — forward-compatible */
    void*       waiter;
} NovaReMutexTLFHandle;

static void _nova_remutex_tlf_close_cb(uv_handle_t* h) { free(h->data); }

/* ── Plan 103.3: ReentrantMutex waiter ─────────────────────────────── */

typedef struct NovaReMutexWaiter {
    NovaWaitNode                 node;   /* who waits, the one outcome word; node.co
                                            * is the owner identity transferred on wake */
    struct NovaReMutexWaiter*    next;
    struct NovaReMutexWaiter*    prev;
    /* The lock_for() timer. NULL for an untimed waiter and for a thread
     * waiter. */
    NovaReMutexTLFHandle*        tlf_handle;
} NovaReMutexWaiter;

/* ── Plan 103.3: ReentrantMutex ─────────────────────────────────────── */

/* Reentrant mutex: same fiber can lock() multiple times without deadlock.
 * Owner identified by mco_running() — the current fiber's coroutine pointer,
 * or NULL for the main (non-fiber) thread.  This is stable across supervised{}
 * boundaries (unlike _nova_active_scope which changes per supervised block).
 *
 * Interaction with Condvar (Plan 103.4): wait() releases ENTIRE lock
 * (lock_count → 0), wake re-acquires with count=1.
 * AI-diagnostic W_REENTRANT_CONDVAR_RECOMMEND if mix detected.
 *
 * unlock() invariants checked unconditionally (Plan 103.3 pattern). */
typedef struct {
    nova_park_mutex_t          mu;
    bool                  locked;
    mco_coro*             owner_coro;  /* mco_running() of owner; NULL = main thread or unlocked */
    int32_t               lock_count;
    NovaReMutexWaiter*    head;
    NovaReMutexWaiter*    tail;
} Nova_ReentrantMutex;

/* Forward-declare timer cb. */
static void _nova_remutex_tlf_timer_cb(uv_timer_t* h);

static inline Nova_ReentrantMutex* Nova_ReentrantMutex_static_new(void) {
    Nova_ReentrantMutex* rm = (Nova_ReentrantMutex*)nova_alloc_uncollectable(sizeof(Nova_ReentrantMutex));
    nova_park_mutex_init(&rm->mu);
    rm->locked     = false;
    rm->owner_coro = NULL;
    rm->lock_count = 0;
    rm->head = rm->tail = NULL;
    return rm;
}

NOVA_HANDOFF_LIST_FN(Nova_ReentrantMutex, NovaReMutexWaiter, head, tail, remutex)

static inline nova_unit Nova_ReentrantMutex_method_lock(Nova_ReentrantMutex* rm) {
    nova_park_mutex_lock(&rm->mu);
    /* Reentrant: same fiber re-acquires without blocking. */
    if (rm->locked && rm->owner_coro == mco_running()) {
        rm->lock_count++;
        nova_park_mutex_unlock(&rm->mu);
        return NOVA_UNIT;
    }
    if (!rm->locked) {
        rm->locked     = true;
        rm->owner_coro = mco_running();
        rm->lock_count = 1;
        nova_park_mutex_unlock(&rm->mu);
        return NOVA_UNIT;
    }
    /* Queue as a waiter (fiber or OS thread) and wait for the handoff:
     * unlock() unlinks the record under rm->mu and transfers the lock. */
    NovaReMutexWaiter w = { .node = { 0 }, .next=NULL, .prev=rm->tail, .tlf_handle=NULL };
    _nova_node_init(&w.node);
    if (rm->tail) rm->tail->next = &w;
    else          rm->head = &w;
    rm->tail = &w;
        /* [registry 221.1 masked-cancel handoff] Return only with the handoff: a dequeued waiter owns the lock. */
    {
        NovaSyncHandoff _h = { rm, &w, &rm->mu, _nova_remutex_handoff_linked,
                               _nova_remutex_handoff_unlink, NULL,
                               w.node.scope, w.node.slot, 0, &w.node.outcome };
        if (!_nova_wait_handoff(&_h, &w.node, -1)) nova_sync_throw_wait_cancel(&_h);
    }
    return NOVA_UNIT;
}

static inline nova_bool Nova_ReentrantMutex_method_reentrant_try_lock(Nova_ReentrantMutex* rm) {
    nova_park_mutex_lock(&rm->mu);
    if (rm->locked && rm->owner_coro == mco_running()) {
        rm->lock_count++;
        nova_park_mutex_unlock(&rm->mu);
        return true;
    }
    if (!rm->locked) {
        rm->locked     = true;
        rm->owner_coro = mco_running();
        rm->lock_count = 1;
        nova_park_mutex_unlock(&rm->mu);
        return true;
    }
    nova_park_mutex_unlock(&rm->mu);
    return false;
}

static inline nova_bool Nova_ReentrantMutex_method_reentrant_lock_for(
        Nova_ReentrantMutex* rm, void* timeout) {
    /* timeout is Nova_Duration* — void* avoids include-order dep. */
    int64_t tnanos = *(int64_t*)timeout;
    if (tnanos <= 0) return Nova_ReentrantMutex_method_reentrant_try_lock(rm);
    nova_park_mutex_lock(&rm->mu);
    /* Reentrant fast-path. */
    if (rm->locked && rm->owner_coro == mco_running()) {
        rm->lock_count++;
        nova_park_mutex_unlock(&rm->mu);
        return true;
    }
    if (!rm->locked) {
        rm->locked     = true;
        rm->owner_coro = mco_running();
        rm->lock_count = 1;
        nova_park_mutex_unlock(&rm->mu);
        return true;
    }
    /* Queue as a timed waiter. A fiber arms a libuv timer; an OS thread
     * sleeps its deadline on its own record. */
    uint64_t delay_ms = (uint64_t)((tnanos + 999999LL) / 1000000LL);
    if (delay_ms == 0) delay_ms = 1;
    NovaReMutexWaiter w = { .node = { 0 }, .next=NULL, .prev=rm->tail, .tlf_handle=NULL };
    _nova_node_init(&w.node);
    if (rm->tail) rm->tail->next = &w;
    else          rm->head = &w;
    rm->tail = &w;
    if (_nova_node_fiber(&w.node)) {
        NovaReMutexTLFHandle* handle = (NovaReMutexTLFHandle*)malloc(sizeof(NovaReMutexTLFHandle));
        if (!handle) {
            _nova_remutex_handoff_unlink(rm, &w, NULL);
            nova_park_mutex_unlock(&rm->mu);
            return false;
        }
        handle->relock     = (void*)rm;
        handle->waiter     = &w;
        handle->timer.data = handle;
        w.tlf_handle = handle;
        /* A timer that cannot be started ends the wait here, like its
         * expiry would. */
        int rc = uv_timer_init(nova_current_loop(), &handle->timer);
        if (rc != 0) {
            handle->waiter = NULL;
            w.tlf_handle = NULL;
            _nova_remutex_handoff_unlink(rm, &w, NULL);
            nova_park_mutex_unlock(&rm->mu);
            free(handle);
            return false;
        }
        rc = nova_timer_start_rel(&handle->timer, _nova_remutex_tlf_timer_cb, delay_ms);
        if (rc != 0) {
            handle->waiter = NULL;
            w.tlf_handle = NULL;
            _nova_remutex_handoff_unlink(rm, &w, NULL);
            nova_park_mutex_unlock(&rm->mu);
            uv_close((uv_handle_t*)&handle->timer, _nova_remutex_tlf_close_cb);
            return false;
        }
    }
        /* [registry 221.1 masked-cancel handoff] Return only with the handoff or with the timer. */
    {
        NovaSyncHandoff _h = { rm, &w, &rm->mu, _nova_remutex_handoff_linked,
                               _nova_remutex_handoff_unlink, _nova_remutex_handoff_retire,
                               w.node.scope, w.node.slot, 0, &w.node.outcome };
        if (!_nova_wait_handoff(&_h, &w.node, tnanos)) nova_sync_throw_wait_cancel(&_h);
    }
    return _nova_node_outcome(&w.node) == NOVA_WAIT_GRANTED;
}

static inline nova_unit Nova_ReentrantMutex_method_unlock(Nova_ReentrantMutex* rm) {
    nova_park_mutex_lock(&rm->mu);
    /* Unconditional invariant checks (Plan 103.3 pattern). */
    if (!rm->locked || rm->owner_coro != mco_running()) {
        nova_park_mutex_unlock(&rm->mu);
        Nova_Fail_fail(nova_str_from_cstr("ReentrantMutex.unlock() called by non-owner fiber or mutex not locked"));
        nova_throw(nova_str_from_cstr("ReentrantMutex.unlock() called by non-owner fiber or mutex not locked"));
    }
    rm->lock_count--;
    if (rm->lock_count > 0) {
        nova_park_mutex_unlock(&rm->mu);
        return NOVA_UNIT;
    }
    /* lock_count == 0: release ownership. */
    rm->locked     = false;
    rm->owner_coro = NULL;
    /* Hand the lock to the first waiter in line. A record whose wait
     * already ended (its outcome is not PENDING) is dropped and skipped. */
    while (rm->head) {
        NovaReMutexWaiter* w = rm->head;
        rm->head = w->next;
        if (rm->head) rm->head->prev = NULL;
        else          rm->tail = NULL;
        w->next = w->prev = NULL;
        if (_nova_node_outcome(&w->node) != NOVA_WAIT_PENDING) continue;
        /* Plan 103.3: nullify handle->waiter before the wake so timer_cb
         * becomes a no-op. */
        if (w->tlf_handle) w->tlf_handle->waiter = NULL;
        rm->locked     = true;
        rm->owner_coro = w->node.co;   /* transfer ownership to waiter's fiber */
        rm->lock_count = 1;
        /* The record is unlinked and the outcome written under rm->mu;
         * the waiter's wake is won under the same lock and dispatched
         * after its release. */
        NOVA_DWAKE(dw);
        _nova_node_wake(&w->node, NOVA_WAIT_GRANTED, &dw);
        NOVA_DWAKE_EXIT(rm, &dw, nova_park_mutex_unlock(&rm->mu));
        return NOVA_UNIT;
    }
    nova_park_mutex_unlock(&rm->mu);
    return NOVA_UNIT;
}

/* Plan 103.3: lock_count() — depth for current fiber, 0 if not owner. */
static inline nova_int Nova_ReentrantMutex_method_lock_count(const Nova_ReentrantMutex* rm) {
    /* Read under mu for consistency (caller may use for debugging). */
    Nova_ReentrantMutex* mrm = (Nova_ReentrantMutex*)rm; /* cast away const for mu */
    nova_park_mutex_lock(&mrm->mu);
    nova_int count = 0;
    if (rm->locked && rm->owner_coro == mco_running()) {
        count = (nova_int)rm->lock_count;
    }
    nova_park_mutex_unlock(&mrm->mu);
    return count;
}

/* ReentrantMutex TLF timer callback. */
static void _nova_remutex_tlf_timer_cb(uv_timer_t* h) {
    NovaReMutexTLFHandle* handle = (NovaReMutexTLFHandle*)h->data;
    Nova_ReentrantMutex* rm = (Nova_ReentrantMutex*)handle->relock;
    NOVA_DWAKE(dw);
    nova_park_mutex_lock(&rm->mu);
    NovaReMutexWaiter* w = (NovaReMutexWaiter*)handle->waiter;
    if (w != NULL) {
        /* The timer won: it unlinks the record under rm->mu and writes the
         * outcome before the wake, so unlock() finds nothing to hand over. */
        handle->waiter = NULL;
        _nova_remutex_handoff_unlink(rm, w, &dw);
        _nova_node_wake(&w->node, NOVA_WAIT_TIMED_OUT, &dw);
    }
    /* Else: unlock() or the waiter's cancel already retired the handle;
     * this timer fires as a no-op. */
    NOVA_DWAKE_EXIT(rm, &dw, nova_park_mutex_unlock(&rm->mu));
    uv_close((uv_handle_t*)h, _nova_remutex_tlf_close_cb);
}

/* ── Test door (registry 221.1, walk after unlock; Vela WH) ───────────
 *
 * The waker of a wake-all primitive (WaitGroup.done, CountDownLatch
 * count_down) takes the waiter list off the primitive under its lock and
 * walks it after the unlock. That walk is a window a fixture cannot order
 * its steps by: a waiter the walk has not reached yet is free to leave by
 * cancel meanwhile, and its record lives on that fiber's stack.
 *
 * nova_fn_<prim>_wake_walk_door_arm(res) parks the calling fiber until the
 * waker of `res` has released the primitive's lock with a list in hand.
 * There the waker publishes HELD, wakes the arming fiber and HOLDS its
 * thread until nova_fn_<prim>_wake_walk_door_release(res) (10 s at most);
 * the arming fiber plays the other side of the interleaving in the hold.
 * The release also lets the arming fiber go if no waker came for it
 * (RELEASED), so a fixture can tell the waker's wake from a stranger's:
 * an arming fiber that returns with the door still ARMED was woken by
 * somebody who does not belong to the primitive. Arm before the waker can
 * reach that point. The door state is embedded in the primitive; unarmed
 * costs one acquire load. Fixtures only. The hold starts right after the
 * unlock, so whatever the waker still does with the records afterwards
 * happens inside the hold. */

#define NOVA_WAKE_WALK_DOOR_OFF      0
#define NOVA_WAKE_WALK_DOOR_ARMED    1
#define NOVA_WAKE_WALK_DOOR_HELD     2
#define NOVA_WAKE_WALK_DOOR_RELEASED 3

typedef struct NovaWakeWalkDoor {
    void*            res;       /* the primitive (identity check) */
    int              armed;     /* NOVA_WAKE_WALK_DOOR_* */
    int              releases;  /* bumped by release */
    mco_coro*        co;        /* the arming fiber, parked in _arm */
} NovaWakeWalkDoor;

/* Wake the arming fiber by pointer. Called once per arming: whoever moves
 * the door out of ARMED (the waker, or the release) is the only waker, and
 * the fiber is still parked in _nova_wake_walk_door_arm -- it can return
 * from its bare park on this wake alone. */
static inline void _nova_wake_walk_door_wake_arming(NovaWakeWalkDoor* d) {
    nova_goready(d->co);
}

/* The waker's side, with the primitive's lock NOT held. Inert unless
 * armed. Holds the waker's thread. */
static inline void _nova_wake_walk_door(NovaWakeWalkDoor* d, void* res) {
    if (!d || d->res != res ||
        __atomic_load_n(&d->armed, __ATOMIC_ACQUIRE) != NOVA_WAKE_WALK_DOOR_ARMED) return;
    int releases = __atomic_load_n(&d->releases, __ATOMIC_ACQUIRE);
    /* The claim: only the side that moves ARMED to HELD wakes the fiber (a
     * release that raced in between has already woken it). */
    int expected = NOVA_WAKE_WALK_DOOR_ARMED;
    if (!__atomic_compare_exchange_n(&d->armed, &expected, NOVA_WAKE_WALK_DOOR_HELD,
                                     false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) return;
    _nova_wake_walk_door_wake_arming(d);
    /* The hold: at most 0.5 s (NOVA_TEST_DOOR_TICKS, sync.h). */
    int64_t ticks = NOVA_TEST_DOOR_TICKS(500 * 1000 * 1000LL);
    for (int64_t waited = 0; waited < ticks; waited++) {
        if (__atomic_load_n(&d->releases, __ATOMIC_ACQUIRE) != releases) break;
        _nova_os_thread_sleep_ns(NOVA_TEST_DOOR_TICK_NS);
    }
    __atomic_store_n(&d->armed, NOVA_WAKE_WALK_DOOR_OFF, __ATOMIC_RELEASE);
}

/* The arming fiber's side: register, then park until the waker holds or
 * the fixture releases. */
static inline void _nova_wake_walk_door_arm(NovaWakeWalkDoor* d, void* prim) {
    if (_nova_active_slot < 0) return;
    d->res      = prim;
    d->releases = 0;
    d->co       = mco_running();
    __atomic_store_n(&d->armed, NOVA_WAKE_WALK_DOOR_ARMED, __ATOMIC_RELEASE);
    nova_sched_park(_nova_active_scope, _nova_active_slot);
}

/* Let the waker go. An armed door that no waker took yet is released
 * instead: its fiber returns with RELEASED. */
static inline void _nova_wake_walk_door_release(NovaWakeWalkDoor* d) {
    int st = __atomic_load_n(&d->armed, __ATOMIC_ACQUIRE);
    if (st == NOVA_WAKE_WALK_DOOR_ARMED) {
        st = __atomic_exchange_n(&d->armed, NOVA_WAKE_WALK_DOOR_RELEASED, __ATOMIC_ACQ_REL);
        if (st == NOVA_WAKE_WALK_DOOR_ARMED) {
            _nova_wake_walk_door_wake_arming(d);
            return;
        }
        if (st != NOVA_WAKE_WALK_DOOR_HELD) return;
    } else if (st != NOVA_WAKE_WALK_DOOR_HELD) {
        return;
    }
    __atomic_fetch_add(&d->releases, 1, __ATOMIC_ACQ_REL);
}

/* ── WaitGroup waiter ──────────────────────────────────────────── */

typedef struct NovaWGWaiter {
    NovaWaitNode         node;   /* who waits, and the one outcome word */
    struct NovaWGWaiter* next;
    struct NovaWGWaiter* prev;
} NovaWGWaiter;

/* ── WaitGroup ─────────────────────────────────────────────────── */

/* Counter-based barrier. add(n) before spawning n workers; each worker
 * calls done() when finished; wait() parks until count reaches zero.
 *
 * Multiple callers may wait() concurrently — all are woken when done()
 * drives count to zero (WakeAll semantics).
 *
 * add() after wait() has started is undefined (same behavior as Go's
 * sync.WaitGroup — add must complete-happens-before any wait).
 *
 * Shape of Go's sync.WaitGroup (waitgroup.go): the counter is one atomic
 * word -- add() and done() never take a lock -- and mu guards the waiter
 * list alone. done() that drives the counter to zero takes the whole list
 * off under mu and wakes every record by pointer under that lock. A
 * waiter links itself under mu and reads the counter under the same lock,
 * so a done() that crosses zero is either before its read (it returns at
 * once) or after its link (it finds the record). */
typedef struct {
    nova_park_mutex_t    mu;    /* guards the waiter list only */
    nova_atomic_int count;      /* atomic: add() / done() take no lock */
    NovaWGWaiter*   head;
    NovaWGWaiter*   tail;
    /* Test door only (registry 221.1, walk after unlock): inert unless a
     * fixture arms it. */
    NovaWakeWalkDoor _wake_door;
} Nova_WaitGroup;

/* Test door (registry 221.1, walk after unlock): how many fibers are
 * queued on `this` in wait(). Observability only. */
static inline nova_int nova_fn_wg_waiter_count(Nova_WaitGroup* wg) {
    nova_int n = 0;
    nova_park_mutex_lock(&wg->mu);
    for (NovaWGWaiter* it = wg->head; it; it = it->next) n++;
    nova_park_mutex_unlock(&wg->mu);
    return n;
}

/* Test door (registry 221.1, walk after unlock): park the calling fiber
 * until the waker of `this` (done() driving the count to zero) has
 * released the lock with the waiter list in hand, and holds there until
 * wg_wake_walk_door_release(). [INV-TODO: №2238] The caller must not be cancelled while it
 * waits. Fixtures only. */
static inline nova_unit nova_fn_wg_wake_walk_door_arm(Nova_WaitGroup* wg) {
    _nova_wake_walk_door_arm(&wg->_wake_door, wg);
    return NOVA_UNIT;
}

/* NOVA_WAKE_WALK_DOOR_ARMED: the door is armed and its fiber parked. If
 * that fiber returns from the arm with the door still here, a stranger woke
 * its slot. NOVA_WAKE_WALK_DOOR_HELD: the waker holds. */
static inline nova_int nova_fn_wg_wake_walk_door_state(Nova_WaitGroup* wg) {
    return (nova_int)__atomic_load_n(&wg->_wake_door.armed, __ATOMIC_ACQUIRE);
}

static inline nova_unit nova_fn_wg_wake_walk_door_release(Nova_WaitGroup* wg) {
    _nova_wake_walk_door_release(&wg->_wake_door);
    return NOVA_UNIT;
}

static inline Nova_WaitGroup* Nova_WaitGroup_static_new(void) {
    Nova_WaitGroup* wg = (Nova_WaitGroup*)nova_alloc(sizeof(Nova_WaitGroup));
    nova_park_mutex_init(&wg->mu);
    __atomic_store_n(&wg->count, 0, __ATOMIC_RELAXED);
    wg->head  = NULL;
    wg->tail  = NULL;
    memset(&wg->_wake_door, 0, sizeof(wg->_wake_door));
    return wg;
}

static inline void _nova_wg_release(Nova_WaitGroup* wg);   /* below, after the list helpers */

static inline nova_unit Nova_WaitGroup_method_add(Nova_WaitGroup* wg, nova_int delta) {
    /* No lock: the counter is the atomic word. A delta that brings it to
     * zero releases the waiters exactly as the last done() does. */
    int32_t now = (int32_t)__atomic_fetch_add(&wg->count, (int32_t)delta,
                                              __ATOMIC_SEQ_CST) + (int32_t)delta;
    if (now == 0) _nova_wg_release(wg);
    return NOVA_UNIT;
}

static inline nova_unit Nova_WaitGroup_method_done(Nova_WaitGroup* wg) {
    int32_t now = (int32_t)__atomic_fetch_sub(&wg->count, 1, __ATOMIC_SEQ_CST) - 1;
    NOVA_SYNC_ASSERT(now >= 0,
                     "WaitGroup.done() called more times than add() — counter underflow");
    if (now == 0) _nova_wg_release(wg);
    return NOVA_UNIT;
}

/* The counter reached zero: take the waiter list off under wg->mu and
 * wake every record by pointer under that lock. The records live on the
 * stacks of the waiters, and a waiter the walk has not reached yet may
 * leave by cancel: it wakes, finds its record gone from the list and
 * returns. So the walk stays under wg->mu -- a waiter can leave its
 * record only by taking that lock (nova_sync_wait_handoff). Registry
 * 221.1 (walk after unlock): the walk used to run after the unlock and
 * read the record of a waiter that had already gone. */

static inline void _nova_wg_release(Nova_WaitGroup* wg) {
    nova_park_mutex_lock(&wg->mu);
    NovaWGWaiter* w = wg->head;
    wg->head = NULL;
    wg->tail = NULL;
    NOVA_DWAKE(dw);
    while (w) {
        NovaWGWaiter* next = w->next;
        w->next = w->prev = NULL;
        _nova_node_wake(&w->node, NOVA_WAIT_GRANTED, &dw);
        w = next;
    }
    NOVA_DWAKE_EXIT(wg, &dw, nova_park_mutex_unlock(&wg->mu));
    /* Test door: whatever the waker still does with the records after the
     * unlock happens inside the hold. Nothing does. */
    _nova_wake_walk_door(&wg->_wake_door, wg);
}

/* The WaitGroup waiter has no timer: linked/unlink only. */
static nova_bool _nova_wg_handoff_linked(void* res, void* w) {
    for (NovaWGWaiter* it = ((Nova_WaitGroup*)res)->head; it; it = it->next)
        if (it == (NovaWGWaiter*)w) return true;
    return false;
}
static void _nova_wg_handoff_unlink(void* res, void* w, NovaDWake* dw) {
    (void)dw; /* wakes nothing */
    Nova_WaitGroup* r = (Nova_WaitGroup*)res;
    NovaWGWaiter* it = (NovaWGWaiter*)w;
    if (it->prev) it->prev->next = it->next; else r->head = it->next;
    if (it->next) it->next->prev = it->prev; else r->tail = it->prev;
}

static inline nova_unit Nova_WaitGroup_method_wait(Nova_WaitGroup* wg) {
    nova_park_mutex_lock(&wg->mu);
    if (__atomic_load_n(&wg->count, __ATOMIC_SEQ_CST) <= 0) {
        nova_park_mutex_unlock(&wg->mu);
        return NOVA_UNIT;
    }
    /* Queue as a waiter (fiber or OS thread) and wait for done() to drive
     * the counter to zero. The counter is read under wg->mu AFTER the
     * link: a done() that crosses zero either saw the count before this
     * link (the load above, or this one, is zero) or takes the list with
     * this record in it. */
    NovaWGWaiter w;
    _nova_node_init(&w.node);
    w.next  = NULL;
    w.prev  = wg->tail;
    if (wg->tail) wg->tail->next = &w;
    else          wg->head = &w;
    wg->tail = &w;
    if (__atomic_load_n(&wg->count, __ATOMIC_SEQ_CST) <= 0) {
        _nova_wg_handoff_unlink(wg, &w, NULL);
        nova_park_mutex_unlock(&wg->mu);
        return NOVA_UNIT;
    }
        /* [registry 221.1 masked-cancel handoff] Return only when done() released the waiter. */
    {
        NovaSyncHandoff _h = { wg, &w, &wg->mu, _nova_wg_handoff_linked,
                               _nova_wg_handoff_unlink, NULL,
                               w.node.scope, w.node.slot, 0, &w.node.outcome };
        if (!_nova_wait_handoff(&_h, &w.node, -1)) nova_sync_throw_wait_cancel(&_h);
    }
    return NOVA_UNIT;
}

/* ── Once waiter ───────────────────────────────────────────────── */

/* Shared with the codegen-emitted OnceCell[T] and Lazy[T] bodies
 * (compiler-codegen/src/codegen/emit_c.rs, emit_once_wait_wait), which fill
 * a record of this type by field name: the layout is not this file's alone
 * to change.
 *
 * What fills it, the emitted waits and the waits of this file alike
 * (run, call_once): `_nova_node_init(&w.node)` -- who waits, its scope and
 * slot, the one outcome word; `next`, linked under the primitive's lock;
 * then `_nova_wait_handoff(&_h, &w.node, -1)`: a fiber parks by the handoff
 * rule (the park releases that lock), an OS thread sleeps in the kernel.
 * The waiter is woken by POINTER to its node -- `_nova_node_wake(&w->node,
 * NOVA_WAIT_GRANTED, dw)` in done() / force() -- never by slot. The emitted
 * wait is one of this file's; the guard reads it (check-vela-wait-discipline:
 * codegen_wait_node, codegen_wake_order).
 *
 * `scope` and `slot` are copies of the node's own fields, written by the
 * filler and read by nobody: the wait and every wake go through `node`.
 * They stay until the emitter stops writing them. */
typedef struct NovaOnceWaiter {
    NovaFiberQueue*        scope;  /* copy of node.scope; not read */
    int                    slot;   /* copy of node.slot; not read */
    struct NovaOnceWaiter* next;   /* singly-linked: LIFO order, but once is
                                    * always just one burst of wakeups */
    /* The waiter: who waits and the one outcome word. */
    NovaWaitNode           node;
} NovaOnceWaiter;

/* ── Once ──────────────────────────────────────────────────────── */

#define NOVA_ONCE_NEW      0   /* not yet started */
#define NOVA_ONCE_RUNNING  1   /* one fiber is executing the once-body */
#define NOVA_ONCE_DONE     2   /* body complete, state is permanent */
#define NOVA_ONCE_POISONED 3   /* call_once body panicked — subsequent calls re-panic */

/* Once guarantees that a body executes exactly once even under concurrency.
 *
 * Usage pattern:
 *
 *   if once.run() {
 *       // executed by exactly one fiber
 *       expensive_init()
 *       once.done()   // MUST call — releases waiting fibers
 *   }
 *   // all fibers reach here after init is complete
 *
 * run() returns true for the first caller (which must call done()).
 * Concurrent callers that arrive while state=RUNNING park until done() fires.
 * All callers that arrive after state=DONE return false immediately.
 *
 * CONTRACT: if run() returns true, the caller MUST call done() exactly once.
 * Failing to call done() leaves all waiting fibers permanently parked.
 *
 * Shape of Go's sync.Once (once.go): one atomic word `done` that every
 * reader loads without a lock, and a lock that serializes the runners and
 * guards the waiter list. The side that stores the terminal state (DONE by
 * the runner, POISONED by a failed body or abort()) does it under the lock,
 * takes the list off under the same lock and wakes every record by
 * pointer. `state` IS that word: the four NOVA_ONCE_* values, written
 * under o->mu (release) and read without it (acquire). */
typedef struct {
    nova_park_mutex_t     mu;
    int              state;    /* NOVA_ONCE_*; atomic: written under mu, read lock-free */
    NovaOnceWaiter*  waiters;
} Nova_Once;

static inline Nova_Once* Nova_Once_static_new(void) {
    Nova_Once* o = (Nova_Once*)nova_alloc(sizeof(Nova_Once));
    nova_park_mutex_init(&o->mu);
    __atomic_store_n(&o->state, NOVA_ONCE_NEW, __ATOMIC_RELAXED);
    o->waiters = NULL;
    return o;
}

/* run(): transitions state NEW→RUNNING for the first caller (returns true).
 * Subsequent callers park (fiber) or spin (OS thread) until DONE, then
 * return false. Callers arriving after DONE return false immediately. */
/* Once keeps a singly-linked LIFO list; the same resume rule. */
static nova_bool _nova_once_handoff_linked(void* res, void* w) {
    for (NovaOnceWaiter* it = ((Nova_Once*)res)->waiters; it; it = it->next)
        if (it == (NovaOnceWaiter*)w) return true;
    return false;
}
static void _nova_once_handoff_unlink(void* res, void* w, NovaDWake* dw) {
    (void)dw; /* wakes nothing */
    NovaOnceWaiter** pp = &((Nova_Once*)res)->waiters;
    while (*pp) {
        if (*pp == (NovaOnceWaiter*)w) { *pp = ((NovaOnceWaiter*)w)->next; return; }
        pp = &(*pp)->next;
    }
}

static inline nova_bool Nova_Once_method_run(Nova_Once* o) {
    /* Fast path: acquire-load without mutex. Safe because DONE is terminal
     * and the release-store in done() synchronizes with this acquire-load. */
    if (__atomic_load_n(&o->state, __ATOMIC_ACQUIRE) == NOVA_ONCE_DONE)
        return false;

    nova_park_mutex_lock(&o->mu);

    if (__atomic_load_n(&o->state, __ATOMIC_ACQUIRE) == NOVA_ONCE_DONE) {
        nova_park_mutex_unlock(&o->mu);
        return false;
    }
    if (o->state == NOVA_ONCE_NEW) {
        __atomic_store_n(&o->state, NOVA_ONCE_RUNNING, __ATOMIC_RELEASE);
        nova_park_mutex_unlock(&o->mu);
        return true;   /* this fiber is the runner */
    }

    /* state == RUNNING: another fiber is executing the once-body. Queue as
     * a waiter (fiber or OS thread) until done() or abort() stores the
     * terminal state. */
    NovaOnceWaiter w;
    _nova_node_init(&w.node);
    w.scope    = w.node.scope;
    w.slot     = w.node.slot;
    w.next     = o->waiters;
    o->waiters = &w;
        /* [registry 221.1 masked-cancel handoff] Return only when done() detached the waiter. */
    {
        NovaSyncHandoff _h = { o, &w, &o->mu, _nova_once_handoff_linked,
                               _nova_once_handoff_unlink, NULL,
                               w.node.scope, w.node.slot, 0, &w.node.outcome };
        if (!_nova_wait_handoff(&_h, &w.node, -1)) nova_sync_throw_wait_cancel(&_h);
    }
    /* Woken by done() — state is NOVA_ONCE_DONE. */
    return false;
}

/* done(): marks the once-body as complete. Wakes all parked waiters.
 * Must be called exactly once, by the fiber that received true from run(). */
static inline nova_unit Nova_Once_method_done(Nova_Once* o) {
    nova_park_mutex_lock(&o->mu);
    /* Plan 103.5: always check (not just in NOVA_DEBUG) — calling done() on a
     * Fresh/Done/Poisoned Once is always a programming error that must surface
     * as a Nova runtime panic (nova_throw path), not a silent no-op.
     * NOVA_SYNC_ASSERT would be a no-op in Dev/Release builds. */
    if (o->state != NOVA_ONCE_RUNNING) {
        nova_park_mutex_unlock(&o->mu);
        Nova_Fail_fail(nova_str_from_cstr("Once.done() called without a matching run() returning true"));
        nova_throw(nova_str_from_cstr("Once.done() called without a matching run() returning true"));
    }
    NOVA_SYNC_ASSERT(o->state == NOVA_ONCE_RUNNING,
                     "Once.done() called without a matching run() returning true");
    /* Release-store: makes the body's side-effects visible to all callers
     * that observe DONE via the acquire-load fast path in run(). */
    __atomic_store_n(&o->state, NOVA_ONCE_DONE, __ATOMIC_RELEASE);
    NovaOnceWaiter* w = o->waiters;
    o->waiters = NULL;
    /* The records are detached here, under o->mu, and woken by pointer
     * under the same lock: a waiter can leave its record only by taking
     * this lock. */
    NOVA_DWAKE(dw);
    while (w) {
        NovaOnceWaiter* next = w->next;
        w->next = NULL;
        _nova_node_wake(&w->node, NOVA_WAIT_GRANTED, &dw);
        w = next;
    }
    NOVA_DWAKE_EXIT(o, &dw, nova_park_mutex_unlock(&o->mu));
    return NOVA_UNIT;
}

/* ── OnceState (Plan 103.5) ────────────────────────────────────────────
 *
 * Pre-declared here so Nova_Once_method_state can reference Nova_OnceState*
 * before the generated code defines it. Tag values must match the variant
 * ORDER declared in std/runtime/sync.nv (OnceState type):
 *   Fresh=0  Running=1  Done=2  Poisoned=3
 * This is coordinated with emit_c.rs (RUNTIME_DEFINED_TYPES "OnceState")
 * and documented in D171.
 */
typedef enum {
    NOVA_TAG_OnceState_Fresh    = 0,
    NOVA_TAG_OnceState_Running  = 1,
    NOVA_TAG_OnceState_Done     = 2,
    NOVA_TAG_OnceState_Poisoned = 3,
} Nova_OnceState_Tag;

typedef struct Nova_OnceState Nova_OnceState;
struct Nova_OnceState {
    Nova_OnceState_Tag tag;
    union { char _dummy; } payload;   /* unit-only variants — MSVC requires ≥1 member */
};

/* Constructors — normally emitted by emit_sum_type; here because OnceState
 * is in RUNTIME_DEFINED_TYPES (emit_sum_type is skipped). */
static inline Nova_OnceState* nova_make_OnceState_Fresh(void) {
    Nova_OnceState* _r = (Nova_OnceState*)nova_alloc(sizeof(Nova_OnceState));
    _r->tag = NOVA_TAG_OnceState_Fresh; return _r;
}
static inline Nova_OnceState* nova_make_OnceState_Running(void) {
    Nova_OnceState* _r = (Nova_OnceState*)nova_alloc(sizeof(Nova_OnceState));
    _r->tag = NOVA_TAG_OnceState_Running; return _r;
}
static inline Nova_OnceState* nova_make_OnceState_Done(void) {
    Nova_OnceState* _r = (Nova_OnceState*)nova_alloc(sizeof(Nova_OnceState));
    _r->tag = NOVA_TAG_OnceState_Done; return _r;
}
static inline Nova_OnceState* nova_make_OnceState_Poisoned(void) {
    Nova_OnceState* _r = (Nova_OnceState*)nova_alloc(sizeof(Nova_OnceState));
    _r->tag = NOVA_TAG_OnceState_Poisoned; return _r;
}

/* call_once(): panic-safe primary API (Plan 103.5, D171).
 *
 * Runs `body` exactly once. `body` is a no-arg closure: fn() -> ()
 * whose C layout is { void* fn; void* env } (NovaClosBase).
 *
 * Panic-safety contract:
 *   - If body panics: state → POISONED (permanent).
 *   - All waiting fibers are woken; they also re-panic.
 *   - Subsequent call_once() on a poisoned Once always re-panics.
 *
 * Concurrent callers while RUNNING: park (fiber) / spin (non-fiber)
 * until the runner finishes, then return normally (DONE) or re-panic (POISONED).
 */
/* Plan 103.5 helper: throw a poison re-panic through the effect system
 * (Nova_Fail_fail), then fall through to nova_throw as raw fallback.
 * Used wherever Once/OnceCell/Lazy re-panics on poisoned state. */
#define NOVA_ONCE_REPANIC(msg) \
    do { \
        Nova_Fail_fail(nova_str_from_cstr(msg)); \
        nova_throw(nova_str_from_cstr(msg));  /* unreachable if Nova_Fail_fail throws */ \
    } while(0)

static inline nova_unit Nova_Once_method_call_once(Nova_Once* o, NovaClosBase* body) {
    /* Fast path A: already done — no-op. */
    int _st = __atomic_load_n(&o->state, __ATOMIC_ACQUIRE);
    if (_st == NOVA_ONCE_DONE) return NOVA_UNIT;
    /* Fast path B: poisoned — re-panic through effect system. */
    if (_st == NOVA_ONCE_POISONED)
        NOVA_ONCE_REPANIC("Once: poisoned by a previous call_once panic");

    nova_park_mutex_lock(&o->mu);

    if (__atomic_load_n(&o->state, __ATOMIC_ACQUIRE) == NOVA_ONCE_DONE) {
        nova_park_mutex_unlock(&o->mu);
        return NOVA_UNIT;
    }
    if (o->state == NOVA_ONCE_POISONED) {
        nova_park_mutex_unlock(&o->mu);
        NOVA_ONCE_REPANIC("Once: poisoned by a previous call_once panic");
    }
    if (o->state == NOVA_ONCE_RUNNING) {
        /* Another fiber is executing the body — queue as a waiter (fiber
         * or OS thread) until the runner stores the terminal state. */
        NovaOnceWaiter _oc_w;
        _nova_node_init(&_oc_w.node);
        _oc_w.scope    = _oc_w.node.scope;
        _oc_w.slot     = _oc_w.node.slot;
        _oc_w.next     = o->waiters;
        o->waiters     = &_oc_w;
                /* [registry 221.1 masked-cancel handoff] Return only when the runner detached the waiter. */
        {
            NovaSyncHandoff _h = { o, &_oc_w, &o->mu, _nova_once_handoff_linked,
                                   _nova_once_handoff_unlink, NULL,
                                   _oc_w.node.scope, _oc_w.node.slot, 0, &_oc_w.node.outcome };
            if (!_nova_wait_handoff(&_h, &_oc_w.node, -1)) nova_sync_throw_wait_cancel(&_h);
        }
        /* Woken by runner — check resulting state. */
        _st = __atomic_load_n(&o->state, __ATOMIC_ACQUIRE);
        if (_st == NOVA_ONCE_DONE) return NOVA_UNIT;
        NOVA_ONCE_REPANIC("Once: poisoned by a previous call_once panic");
    }

    /* state == NEW: we become the runner. */
    __atomic_store_n(&o->state, NOVA_ONCE_RUNNING, __ATOMIC_RELEASE);
    nova_park_mutex_unlock(&o->mu);

    /* Run body with panic capture.
     * Plan 103.5: temporarily clear _nova_handler_Fail so that `throw` inside
     * the body goes through nova_throw → NOVA_TRY, not through a user-installed
     * `with Fail { interrupt () }` handler that would bypass NOVA_TRY and leave
     * Once stuck in RUNNING state. We re-throw via Nova_Fail_fail after state
     * is finalized so user handlers see the panic. */
    NovaBodyInterrupt _oc_interrupt;
    _nova_body_interrupt_mark(&_oc_interrupt);
    NovaVtable_Fail* _oc_saved_fail = _nova_handler_Fail;
    _nova_handler_Fail = NULL;

    NovaFailFrame _oc_frame;
    nova_bool     _oc_panicked = false;
    nova_bool     _oc_cut = false;   /* body returned, its wait was interrupted */
    nova_bool     _oc_cancel = false; /* body left by the CANCEL of its scope */
    void*         _oc_reason = NULL;
    nova_str      _oc_msg;
    if (NOVA_TRY(_oc_frame)) {
        ((nova_unit(*)(void*))body->fn)(body->env);
        nova_fail_pop(); /* success: pop our TRY frame */
        /* Not a success: the body was cut short by a cancel (same shape as
         * the barrier action, sync_barrier.h). DONE would publish an
         * initialization the body never finished; POISONED is the terminal
         * state of a failed body. The runner is not re-thrown: its CANCEL
         * is delivered by the frame that owns the interrupted block. */
        _oc_cut = _nova_body_interrupted(&_oc_interrupt);
    } else {
        _oc_panicked = true;
        _oc_msg = NOVA_CATCH(_oc_frame); /* catch: pops frame + returns msg */
        /* D442: the owner's wait and the child's wait both throw CANCEL.
         * It lands here like a panic -- and it is not one: the cell is
         * POISONED either way (the body did not finish), and the runner
         * must unwind by the CANCEL, not by a Fail. The reason travels on. */
        if (NOVA_CATCH_KIND(_oc_frame) == NOVA_THROW_CANCEL) {
            _oc_cancel = true;
            _oc_reason = NOVA_CATCH_REASON(_oc_frame);
        }
    }

    /* Restore user handler before finalizing + re-throw. */
    _nova_handler_Fail = _oc_saved_fail;

    /* Finalize state and wake all waiters. A cut body and a panicking one
     * share the terminal state: neither finished the initialization. */
    nova_park_mutex_lock(&o->mu);
    __atomic_store_n(&o->state,
                     (_oc_panicked || _oc_cut) ? NOVA_ONCE_POISONED : NOVA_ONCE_DONE,
                     __ATOMIC_RELEASE);
    NovaOnceWaiter* _oc_waiters = o->waiters;
    o->waiters = NULL;
    /* Detached under o->mu, woken by pointer under the same lock. */
    NOVA_DWAKE(dw);
    while (_oc_waiters) {
        NovaOnceWaiter* _oc_next = _oc_waiters->next;
        _oc_waiters->next = NULL;
        _nova_node_wake(&_oc_waiters->node, NOVA_WAIT_GRANTED, &dw);
        _oc_waiters = _oc_next;
    }
    NOVA_DWAKE_EXIT(o, &dw, nova_park_mutex_unlock(&o->mu));

    /* Two ways out of a body that did not finish, one terminal state
     * (POISONED) and two exits:
     *  - cut: a protected body returned after an interruption.
     *    Nothing was caught, so there is no exception to rethrow.
     *  - cancelled: the body LEFT by a CANCEL throw (Rule V5, section
     *    16.1): the runner leaves by the same CANCEL, with the scope's
     *    reason. */
    if (_oc_cut) return NOVA_UNIT;
    if (_oc_cancel) nova_throw_cancel_reason(_oc_msg, _oc_reason);
    /* Re-throw through user handler (Nova_Fail_fail), then nova_throw fallback. */
    if (_oc_panicked) { Nova_Fail_fail(_oc_msg); nova_throw(_oc_msg); }
    return NOVA_UNIT;
}

/* is_completed(): returns true iff state == DONE (body ran successfully).
 * Returns false for Fresh, Running, and Poisoned states. */
static inline nova_bool Nova_Once_method_is_completed(Nova_Once* o) {
    return __atomic_load_n(&o->state, __ATOMIC_ACQUIRE) == NOVA_ONCE_DONE;
}

/* state(): returns heap-allocated OnceState reflecting current state.
 * Mapping: Fresh=0, Running=1, Done=2, Poisoned=3. */
static inline Nova_OnceState* Nova_Once_method_state(Nova_Once* o) {
    int _st = __atomic_load_n(&o->state, __ATOMIC_ACQUIRE);
    Nova_OnceState* _r = (Nova_OnceState*)nova_alloc(sizeof(Nova_OnceState));
    _r->tag = (Nova_OnceState_Tag)_st;
    return _r;
}

/* nova_fn_fence — implements `export external fn fence(ord MemOrdering)`.
 *
 * C name derived by ExternalRegistry: free function → nova_fn_fence.
 * Parameter type MemOrdering maps to Nova_MemOrdering* (heap-pointer ABI).
 *
 * Semantics (D167):
 *  Relaxed — no-op (fence is valid syntactically; has no ordering effect)
 *  Acquire — all subsequent reads/writes happen-after all prior Release stores
 *  Release — all prior reads/writes happen-before all subsequent Acquire loads
 *  AcqRel  — combination Acquire + Release
 *  SeqCst  — total order participation; sequenced relative to all SeqCst ops
 */
static inline nova_unit nova_fn_fence(Nova_MemOrdering* ord) {
    switch (ord->tag) {
        case NOVA_TAG_MemOrdering_Relaxed: /* no-op: valid syntactically */ break;
        case NOVA_TAG_MemOrdering_Acquire: nova_thread_fence_acquire(); break;
        case NOVA_TAG_MemOrdering_Release: nova_thread_fence_release(); break;
        case NOVA_TAG_MemOrdering_AcqRel:  nova_thread_fence_acq_rel(); break;
        case NOVA_TAG_MemOrdering_SeqCst:  nova_thread_fence_seq_cst(); break;
    }
    return NOVA_UNIT;
}

/* === PLAN-103.4 PARALLEL INCLUDES (alphabetical, uncomment in own branch) === */
/* AGENT-B */  #include "sync_barrier.h"
/* AGENT-D */  #include "sync_condvar.h"
/* AGENT-C */  #include "sync_countdown_latch.h"
/* AGENT-A */  #include "sync_semaphore.h"
/* === END PLAN-103.4 PARALLEL INCLUDES === */

/* The typed arms of the wake-hold door (registry 221.1, dispatch under the
 * waker's lock; the door itself is above, before the wait node). The
 * note the fixture reads is taken in nova_sync_wait_handoff, so the arms
 * are the primitives whose waiters resume through it and have a carrier:
 * Mutex and Semaphore. */
static inline nova_unit nova_fn_wake_hold_door_arm_mutex(Nova_Mutex* m) {
    return nova_fn_wake_hold_door_arm(m);
}
static inline nova_unit nova_fn_wake_hold_door_arm_semaphore(Nova_Semaphore* s) {
    return nova_fn_wake_hold_door_arm(s);
}

/* ── Plan 103.9: Consume guard types (D174) ─────────────────────────────
 *
 * Guard types have `type T consume { ptr int }` in Nova (plain record types,
 * NOT external opaque). Codegen emits the C struct; functions here are matched
 * by ExternalRegistry via the consume-method mangling (Plan 100.6 D164):
 *   consume method → Nova_{T}_consume_{name}
 *   regular method → Nova_{T}_method_{name}
 *
 * NOTE: Guard struct FULL DEFINITIONS (with fields) were moved to the TOP
 * of this file (before AtomicInt section) so that sizeof(Nova_MutexGuard)
 * is valid at Nova_Mutex_method_lock allocation site.
 * C typedefs: see line ~79 in this file.
 *
 * D174 design decisions:
 *  - MutexGuard.unlock() = release the lock.
 *  - ReadGuard.unlock() = release read lock.
 *  - WriteGuard.unlock() = release write lock.
 *  - Permit.release() = release permit.
 *  - OnceGuard.commit() = Once → DONE (success).
 *  - OnceGuard.abort() = Once → POISONED (failure).
 */

/* ── MutexGuard ─────────────────────────────────────────────────────────── */

/* Nova_MutexGuard_consume_unlock: release mutex via guard.
 * Called by `MutexGuard @unlock(consume self)`.
 * Mangling: Plan 100.6 D164 consume-bit → Nova_MutexGuard_consume_unlock. */
static inline nova_unit Nova_MutexGuard_consume_unlock(Nova_MutexGuard* g) {
    Nova_Mutex* m = (Nova_Mutex*)(uintptr_t)(uint64_t)g->ptr;
    return Nova_Mutex_method_unlock(m);
}

/* Plan 110 D194 (Cleanup[never]): Nova_MutexGuard_consume_cleanup.
 * Called by ConsumeScope codegen на scope-exit. Outcome игнорируется —
 * unlock fires unconditionally (mutex semantics: always release).
 * `void*` для outcome avoids forward-decl dependency on Nova_ScopeOutcome
 * typedef (generated after sync_primitives.h include order). */
static inline nova_unit Nova_MutexGuard_consume_cleanup(Nova_MutexGuard* g, void* outcome) {
    (void)outcome;
    return Nova_MutexGuard_consume_unlock(g);
}

/* ── ReadGuard ──────────────────────────────────────────────────────────── */

/* Nova_ReadGuard_consume_unlock: release read lock via guard.
 * Called by `ReadGuard @unlock(consume self)`. */
static inline nova_unit Nova_ReadGuard_consume_unlock(Nova_ReadGuard* g) {
    Nova_RwLock* rw = (Nova_RwLock*)(uintptr_t)(uint64_t)g->ptr;
    return Nova_RwLock_method_read_unlock(rw);
}

static inline nova_unit Nova_ReadGuard_consume_cleanup(Nova_ReadGuard* g, void* outcome) {
    (void)outcome;
    return Nova_ReadGuard_consume_unlock(g);
}

/* ── WriteGuard ─────────────────────────────────────────────────────────── */

/* Nova_WriteGuard_consume_unlock: release write lock via guard.
 * Called by `WriteGuard @unlock(consume self)`. */
static inline nova_unit Nova_WriteGuard_consume_unlock(Nova_WriteGuard* g) {
    Nova_RwLock* rw = (Nova_RwLock*)(uintptr_t)(uint64_t)g->ptr;
    return Nova_RwLock_method_write_unlock(rw);
}

static inline nova_unit Nova_WriteGuard_consume_cleanup(Nova_WriteGuard* g, void* outcome) {
    (void)outcome;
    return Nova_WriteGuard_consume_unlock(g);
}

/* ── Permit ─────────────────────────────────────────────────────────────── */

/* Nova_Permit_consume_release: release permit via guard.
 * Called by `Permit @release(consume self)`. */
static inline nova_unit Nova_Permit_consume_release(Nova_Permit* p) {
    Nova_Semaphore* s = (Nova_Semaphore*)(uintptr_t)(uint64_t)p->ptr;
    return Nova_Semaphore_method_release(s);
}

static inline nova_unit Nova_Permit_consume_cleanup(Nova_Permit* p, void* outcome) {
    (void)outcome;
    return Nova_Permit_consume_release(p);
}

/* ── OnceGuard ──────────────────────────────────────────────────────────── */

/* Nova_Once_method_start: returns true if this fiber won the race.
 * Equivalent to Nova_Once_method_run() — same state machine.
 * D174: In Nova, start() is implemented as a Nova-body fn that calls
 * @start_won() (external) and constructs an OnceGuard on the heap when true. */
static inline nova_bool Nova_Once_method_start_won(Nova_Once* o) {
    return Nova_Once_method_run(o);
}

/* Nova_Once_method_make_guard: allocate an OnceGuard for this Once.
 * Called by Nova start() body after start_won() returns true. */
static inline Nova_OnceGuard* Nova_Once_method_make_guard(Nova_Once* o) {
    Nova_OnceGuard* g = (Nova_OnceGuard*)nova_alloc(sizeof(Nova_OnceGuard));
    g->ptr = (nova_int)(uintptr_t)o;
    return g;
}

/* Nova_OnceGuard_consume_commit: Once → DONE. Calls done().
 * Called by `OnceGuard @commit(consume self)`. */
static inline nova_unit Nova_OnceGuard_consume_commit(Nova_OnceGuard* g) {
    Nova_Once* o = (Nova_Once*)(uintptr_t)(uint64_t)g->ptr;
    return Nova_Once_method_done(o);
}

/* Nova_OnceGuard_consume_abort: Once → POISONED. Wakes waiters.
 * Called by `OnceGuard @abort(consume self)`.
 * D174: abort = failed init. Once → POISONED; subsequent callers re-panic. */
static inline nova_unit Nova_OnceGuard_consume_abort(Nova_OnceGuard* g) {
    Nova_Once* o = (Nova_Once*)(uintptr_t)(uint64_t)g->ptr;
    nova_park_mutex_lock(&o->mu);
    /* The terminal state is stored under o->mu, then the list is taken
     * off under the same lock and every record is woken by pointer: the
     * waiters re-panic via call_once / run() on resume. */
    __atomic_store_n(&o->state, NOVA_ONCE_POISONED, __ATOMIC_RELEASE);
    NovaOnceWaiter* cur = o->waiters;
    o->waiters = NULL;
    NOVA_DWAKE(dw);
    while (cur) {
        NovaOnceWaiter* next = cur->next;
        cur->next = NULL;
        _nova_node_wake(&cur->node, NOVA_WAIT_GRANTED, &dw);
        cur = next;
    }
    NOVA_DWAKE_EXIT(o, &dw, nova_park_mutex_unlock(&o->mu));
    return NOVA_UNIT;
}

/* === END PLAN-103.9 CONSUME GUARDS === */

/* ── Test door (rework RS1, rule В4): an OS thread with no fiber waits ──
 *
 * The non-fiber path of a wait (an OS thread outside every supervised
 * scope) has no fixture of its own: user code always runs on a fiber. The
 * four doors below start a plain thread and let it wait on the primitive
 * the calling fiber holds; the caller keeps the hold for `held_ns`, the
 * door releases the primitive and joins the thread. What comes back is
 * the CPU time the thread burned INSIDE its wait: a thread that sleeps
 * burns microseconds, a thread that spins burns the whole hold (the
 * carrier is thread_waiter_bounded.nv).
 *
 *   mutex_thread_wait(m, held_ns, timeout_ns): lock() when timeout_ns < 0,
 *       else lock_for(timeout_ns). Returns the thread's CPU time negated
 *       when the deadline ended the wait.
 *   park_mutex_thread_wait(m, held_ns): the thread takes and releases
 *       m->mu alone (nova_park_mutex_lock, sync.h).
 *   wg_thread_wait(wg, held_ns): add(1) on the caller, wait() on the
 *       thread, done() after the hold.
 *   once_thread_wait(o, held_ns): the caller is the runner (run() true),
 *       the thread waits in run(), done() after the hold.
 * A thread that could not be started is reported as a full spin (the
 * hold itself): the carrier must not pass on a door that did not run. */

#if !defined(_WIN32)
  #include <pthread.h>
#endif

#define NOVA_THREAD_PROBE_LOCK    0
#define NOVA_THREAD_PROBE_LOCK_FOR 1
#define NOVA_THREAD_PROBE_WG_WAIT 2
#define NOVA_THREAD_PROBE_ONCE_RUN 3
#define NOVA_THREAD_PROBE_PARK_MUTEX 4

typedef struct {
    void*   res;
    int     kind;
    int64_t timeout_ns;
    int64_t cpu_ns;     /* -1 until the thread returns */
    int     acquired;
} NovaThreadProbe;

static inline int64_t _nova_thread_cpu_ns(void) {
#if defined(_WIN32)
    FILETIME c, e, k, u;
    if (!GetThreadTimes(GetCurrentThread(), &c, &e, &k, &u)) return -1;
    /* FILETIME halves are DWORDs. Widen before shifting, even on Win64. */
    const uint64_t user = ((uint64_t)u.dwHighDateTime << 32) | u.dwLowDateTime;
    const uint64_t kernel = ((uint64_t)k.dwHighDateTime << 32) | k.dwLowDateTime;
    return (int64_t)((user + kernel) * 100);
#elif defined(CLOCK_THREAD_CPUTIME_ID)
    struct timespec t;
    clock_gettime(CLOCK_THREAD_CPUTIME_ID, &t);
    return (int64_t)t.tv_sec * 1000000000LL + t.tv_nsec;
#else
    return -1;
#endif
}

#if defined(_WIN32)
static DWORD WINAPI _nova_thread_probe_main(LPVOID p) {
#else
static void* _nova_thread_probe_main(void* p) {
#endif
    NovaThreadProbe* c = (NovaThreadProbe*)p;
    int64_t t0 = _nova_thread_cpu_ns();
    switch (c->kind) {
        case NOVA_THREAD_PROBE_LOCK: {
            Nova_MutexGuard g;
            Nova_Mutex_method_lock__sret((Nova_Mutex*)c->res, &g);
            Nova_Mutex_method_unlock((Nova_Mutex*)c->res);
            c->acquired = 1;
            break;
        }
        case NOVA_THREAD_PROBE_LOCK_FOR: {
            c->acquired = Nova_Mutex_method_lock_for_raw((Nova_Mutex*)c->res, &c->timeout_ns);
            if (c->acquired) Nova_Mutex_method_unlock((Nova_Mutex*)c->res);
            break;
        }
        case NOVA_THREAD_PROBE_WG_WAIT:
            Nova_WaitGroup_method_wait((Nova_WaitGroup*)c->res);
            c->acquired = 1;
            break;
        case NOVA_THREAD_PROBE_ONCE_RUN:
            (void)Nova_Once_method_run((Nova_Once*)c->res);
            c->acquired = 1;
            break;
        case NOVA_THREAD_PROBE_PARK_MUTEX:
            nova_park_mutex_lock(&((Nova_Mutex*)c->res)->mu);
            nova_park_mutex_unlock(&((Nova_Mutex*)c->res)->mu);
            c->acquired = 1;
            break;
        default:
            break;
    }
    c->cpu_ns = _nova_thread_cpu_ns() - t0;
#if defined(_WIN32)
    return 0;
#else
    return NULL;
#endif
}

/* The door's own state across "start -- hold -- release -- join". */
typedef struct {
    NovaThreadProbe c;
#if defined(_WIN32)
    HANDLE h;
#else
    pthread_t t;
#endif
    int started;
} NovaThreadProbeRun;

/* Start the waiting thread. False: the thread could not be started. */
static inline nova_bool _nova_thread_probe_start(NovaThreadProbeRun* r, int kind,
                                                 void* res, int64_t timeout_ns) {
    r->c.res       = res;
    r->c.kind      = kind;
    r->c.timeout_ns = timeout_ns;
    r->c.cpu_ns    = -1;
    r->c.acquired  = -1;
#if defined(_WIN32)
    r->h = CreateThread(NULL, 0, _nova_thread_probe_main, &r->c, 0, NULL);
    r->started = (r->h != NULL);
#else
    r->started = (pthread_create(&r->t, NULL, _nova_thread_probe_main, &r->c) == 0);
#endif
    return (nova_bool)r->started;
}

/* Keep the hold: the caller's primitive stays held for `held_ns`. */
static inline void _nova_thread_probe_hold(nova_int held_ns) {
    if (held_ns <= 0) return;
#if defined(_WIN32)
    Sleep((DWORD)((held_ns + 999999LL) / 1000000LL));
#else
    struct timespec hold;
    hold.tv_sec  = (time_t)(held_ns / 1000000000LL);
    hold.tv_nsec = (long)(held_ns % 1000000000LL);
    while (nanosleep(&hold, &hold) != 0) { /* until the hold is over */ }
#endif
}

/* Join the thread. The timed lock reports a deadline as negated CPU time;
 * a thread that never started as a full spin (the hold).
 *
 * The negated value is always strictly negative: -(cpu + 1). A thread that
 * slept through its whole deadline can have burned NO measurable CPU --
 * GetThreadTimes of Windows counts in units of 15.6 ms, so a 100 ms sleep
 * reads as 0 -- and the plain negation of zero is zero, which the caller
 * reads as "the lock was granted" (the carrier thread_waiter_bounded.nv
 * reported exactly that on MSVC). One nanosecond of offset keeps the two
 * outcomes apart whatever the clock's resolution. */
static inline nova_int _nova_thread_probe_join(NovaThreadProbeRun* r, nova_int held_ns) {
    if (!r->started) return held_ns;
#if defined(_WIN32)
    WaitForSingleObject(r->h, INFINITE);
    CloseHandle(r->h);
#else
    pthread_join(r->t, NULL);
#endif
    if (r->c.cpu_ns < 0) return held_ns;
    if (r->c.kind == NOVA_THREAD_PROBE_LOCK_FOR && !r->c.acquired)
        return (nova_int)-(r->c.cpu_ns + 1);
    return (nova_int)r->c.cpu_ns;
}

static inline nova_int nova_fn_mutex_thread_wait(Nova_Mutex* m, nova_int held_ns,
                                                 nova_int timeout_ns) {
    if (!m || held_ns <= 0) return 0;
    Nova_MutexGuard g;
    Nova_Mutex_method_lock__sret(m, &g);
    NovaThreadProbeRun r;
    int kind = timeout_ns < 0 ? NOVA_THREAD_PROBE_LOCK : NOVA_THREAD_PROBE_LOCK_FOR;
    if (!_nova_thread_probe_start(&r, kind, m, timeout_ns)) {
        Nova_Mutex_method_unlock(m);
        return held_ns;
    }
    _nova_thread_probe_hold(held_ns);
    Nova_Mutex_method_unlock(m);
    return _nova_thread_probe_join(&r, held_ns);
}

static inline nova_int nova_fn_park_mutex_thread_wait(Nova_Mutex* m, nova_int held_ns) {
    if (!m || held_ns <= 0) return 0;
    NovaThreadProbeRun r;
    nova_park_mutex_lock(&m->mu);
    if (!_nova_thread_probe_start(&r, NOVA_THREAD_PROBE_PARK_MUTEX, m, -1)) {
        nova_park_mutex_unlock(&m->mu);
        return held_ns;
    }
    _nova_thread_probe_hold(held_ns);
    nova_park_mutex_unlock(&m->mu);
    return _nova_thread_probe_join(&r, held_ns);
}

static inline nova_int nova_fn_wg_thread_wait(Nova_WaitGroup* wg, nova_int held_ns) {
    if (!wg || held_ns <= 0) return 0;
    Nova_WaitGroup_method_add(wg, 1);
    NovaThreadProbeRun r;
    if (!_nova_thread_probe_start(&r, NOVA_THREAD_PROBE_WG_WAIT, wg, -1)) {
        Nova_WaitGroup_method_done(wg);
        return held_ns;
    }
    _nova_thread_probe_hold(held_ns);
    Nova_WaitGroup_method_done(wg);
    return _nova_thread_probe_join(&r, held_ns);
}

static inline nova_int nova_fn_once_thread_wait(Nova_Once* o, nova_int held_ns) {
    if (!o || held_ns <= 0) return 0;
    if (!Nova_Once_method_run(o)) return 0;
    NovaThreadProbeRun r;
    if (!_nova_thread_probe_start(&r, NOVA_THREAD_PROBE_ONCE_RUN, o, -1)) {
        Nova_Once_method_done(o);
        return held_ns;
    }
    _nova_thread_probe_hold(held_ns);
    Nova_Once_method_done(o);
    return _nova_thread_probe_join(&r, held_ns);
}


/* ── Plan 244 (owner 2026-12-06): atomic cells ──────────────────────────
 *
 * `AtomicIntCell` / `AtomicBoolCell` (std/src/runtime/sync.nv): ONE atomic
 * word behind an opaque handle, the `Mutex(*())` shape. A .nv wrapper
 * record over the #no_copy value atomic would inherit #no_copy (D447
 * poisons through by-value fields) and could not sit in a copyable
 * record — the whole point of the cell. The handle copies; the word
 * stays single.
 *
 * Uncollectable like the mutex: the handle may live in a bare stack
 * local while workers materialize, and Boehm can miss that root on
 * Windows (see Nova_Mutex_static_new). A cell is long-lived by design. */

typedef struct { nova_int v; } Nova_AtomicIntCell;
typedef struct { nova_bool v; } Nova_AtomicBoolCell;

static inline Nova_AtomicIntCell* Nova_AtomicIntCell_static_new(nova_int v) {
    Nova_AtomicIntCell* c = (Nova_AtomicIntCell*)nova_alloc_uncollectable(sizeof(Nova_AtomicIntCell));
    __atomic_store_n(&c->v, v, __ATOMIC_RELAXED);
    return c;
}
static inline nova_int Nova_AtomicIntCell_method_load_MemOrdering(const Nova_AtomicIntCell* c, const Nova_MemOrdering* ord) { return __atomic_load_n(&c->v, nova_mo_c(ord)); }
static inline nova_int Nova_AtomicIntCell_method_load(const Nova_AtomicIntCell* c) { return __atomic_load_n(&c->v, __ATOMIC_SEQ_CST); }
static inline nova_unit Nova_AtomicIntCell_method_store_MemOrdering(Nova_AtomicIntCell* c, nova_int v, const Nova_MemOrdering* ord) { __atomic_store_n(&c->v, v, nova_mo_c(ord)); return NOVA_UNIT; }
static inline nova_unit Nova_AtomicIntCell_method_store_int(Nova_AtomicIntCell* c, nova_int v) { __atomic_store_n(&c->v, v, __ATOMIC_SEQ_CST); return NOVA_UNIT; }
static inline nova_int Nova_AtomicIntCell_method_swap_MemOrdering(Nova_AtomicIntCell* c, nova_int v, const Nova_MemOrdering* ord) { return __atomic_exchange_n(&c->v, v, nova_mo_c(ord)); }
static inline nova_int Nova_AtomicIntCell_method_swap_int(Nova_AtomicIntCell* c, nova_int v) { return __atomic_exchange_n(&c->v, v, __ATOMIC_SEQ_CST); }
static inline nova_int Nova_AtomicIntCell_method_fetch_add_MemOrdering(Nova_AtomicIntCell* c, nova_int v, const Nova_MemOrdering* ord) { return __atomic_fetch_add(&c->v, v, nova_mo_c(ord)); }
static inline nova_int Nova_AtomicIntCell_method_fetch_add_int(Nova_AtomicIntCell* c, nova_int v) { return __atomic_fetch_add(&c->v, v, __ATOMIC_SEQ_CST); }
static inline nova_int Nova_AtomicIntCell_method_fetch_sub_MemOrdering(Nova_AtomicIntCell* c, nova_int v, const Nova_MemOrdering* ord) { return __atomic_fetch_sub(&c->v, v, nova_mo_c(ord)); }
static inline nova_int Nova_AtomicIntCell_method_fetch_sub_int(Nova_AtomicIntCell* c, nova_int v) { return __atomic_fetch_sub(&c->v, v, __ATOMIC_SEQ_CST); }
static inline NovaTuple_CasRawInt Nova_AtomicIntCell_method_cmpxchg(Nova_AtomicIntCell* c, nova_int e, nova_int d, nova_bool weak, const Nova_MemOrdering* s, const Nova_MemOrdering* f) {
    nova_bool ok = (nova_bool)__atomic_compare_exchange_n(&c->v, &e, d, weak, nova_mo_c(s), nova_mo_c(f));
    NovaTuple_CasRawInt r; r.ok = ok; r.witness = e; return r;
}
/* The SeqCst door without enum arguments: an enum literal at an extern
 * call site is a heap allocation (`nova_make_MemOrdering_*`), which the
 * select arbiter's hot path cannot pay per operation. */
static inline NovaTuple_CasRawInt Nova_AtomicIntCell_method_cmpxchg_sc(Nova_AtomicIntCell* c, nova_int e, nova_int d, nova_bool weak) {
    nova_bool ok = (nova_bool)__atomic_compare_exchange_n(&c->v, &e, d, weak, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST);
    NovaTuple_CasRawInt r; r.ok = ok; r.witness = e; return r;
}

static inline Nova_AtomicBoolCell* Nova_AtomicBoolCell_static_new(nova_bool v) {
    Nova_AtomicBoolCell* c = (Nova_AtomicBoolCell*)nova_alloc_uncollectable(sizeof(Nova_AtomicBoolCell));
    __atomic_store_n(&c->v, v, __ATOMIC_RELAXED);
    return c;
}
static inline nova_bool Nova_AtomicBoolCell_method_load_MemOrdering(const Nova_AtomicBoolCell* c, const Nova_MemOrdering* ord) { return __atomic_load_n(&c->v, nova_mo_c(ord)); }
static inline nova_bool Nova_AtomicBoolCell_method_load(const Nova_AtomicBoolCell* c) { return __atomic_load_n(&c->v, __ATOMIC_SEQ_CST); }
static inline nova_unit Nova_AtomicBoolCell_method_store_MemOrdering(Nova_AtomicBoolCell* c, nova_bool v, const Nova_MemOrdering* ord) { __atomic_store_n(&c->v, v, nova_mo_c(ord)); return NOVA_UNIT; }
static inline nova_unit Nova_AtomicBoolCell_method_store_bool(Nova_AtomicBoolCell* c, nova_bool v) { __atomic_store_n(&c->v, v, __ATOMIC_SEQ_CST); return NOVA_UNIT; }
static inline nova_bool Nova_AtomicBoolCell_method_swap_MemOrdering(Nova_AtomicBoolCell* c, nova_bool v, const Nova_MemOrdering* ord) { return __atomic_exchange_n(&c->v, v, nova_mo_c(ord)); }
static inline nova_bool Nova_AtomicBoolCell_method_swap_bool(Nova_AtomicBoolCell* c, nova_bool v) { return __atomic_exchange_n(&c->v, v, __ATOMIC_SEQ_CST); }

/* ── Plan 244 (owner 2026-12-06): direct fiber park/wake for .nv ────────
 *
 * The std layer (std/src/runtime/sync.nv) exposes three functions over
 * this block: `fiber_wake_token()`, `fiber_wake(scope, slot)` and
 * `fiber_park_until_ns(pred, timeout_ns)`. They exist so that a wait
 * written in Nova parks the fiber DIRECTLY (one scheduler park with a
 * readiness predicate) instead of building a Mutex+Condvar tower per
 * wait — the measured remainder of the nvchan `select` gap over the
 * builtin select (plan 244, 0.1.12).
 *
 * Contract (mirrored in the spec amendment to D92/D93):
 *  - the predicate is the READINESS condition; it is re-checked on every
 *    wake, so a spurious wake is harmless (park_until re-parks);
 *  - a wake racing the check-then-park window is latched by the park
 *    latch (NIL/WAIT/READY/DISPATCHED) — nothing is lost;
 *  - `fiber_wake` on a token whose fiber is not parked is a no-op. The
 *    token is a (scope, slot) PAIR, not a fiber: it stops naming its
 *    fiber the moment that fiber leaves its park. So the wake does not
 *    address the slot (rule В2; a blind wake by slot is the №656 hazard
 *    -- the slot may already be held by the next fiber of the queue, and
 *    parked in another primitive). The parked fiber REGISTERS a node
 *    keyed by its (scope, slot) and carrying its own pointer; the wake
 *    looks the key up under the registry lock and wakes the node's fiber
 *    by pointer, under that lock. The caller synchronises token hand-out
 *    and wake through its own lock, exactly the discipline a Condvar
 *    waiter gets from `cv->mu`; a stale token either finds nobody or
 *    finds the next occupant of the slot, whose predicate re-check turns
 *    the wake into a no-op;
 *  - a scope cancel interrupts the park and throws, like Condvar.wait;
 *  - timeout < 0 means "no deadline". The deadline state is a HEAP block
 *    because the timer handle must stay valid until the loop processes
 *    its close, which may be after this call returns (the woken fiber
 *    can resume on another worker). The handle is created on the loop of
 *    the parking moment and closed through `nova_loop_defer_close`
 *    (Plan 83.10.2: the close runs on the owning loop's thread) — never
 *    touched from the resuming thread; that cross-thread touch is the
 *    376 class;
 *  - the wait has ONE outcome word (rule В6, NovaWaitNode.outcome of the
 *    primitives above). The deadline timer takes it with a CAS while it
 *    is PENDING; the fiber that leaves the park writes the final word --
 *    and a timer racing it finds the word taken. Ready beats the deadline
 *    and the cancel: the fiber classifies after its wake and its word is
 *    the last one. */

typedef struct { nova_int scope; nova_int slot; } NovaTuple_WakeToken;

/* The parked fiber's node in the wake registry. */
typedef struct NovaParkNode {
    NovaFiberQueue*       scope;
    int                   slot;
    mco_coro*             co;
    struct NovaParkNode*  next;
    nova_bool             linked;   /* under _nova_park_reg_mu */
} NovaParkNode;

#define NOVA_PARK_REGISTRY_BUCKETS 257

/* Zero-initialized: an unlocked nova_park_mutex_t and empty buckets. */
static nova_park_mutex_t _nova_park_reg_mu = { 0 };
static NovaParkNode*     _nova_park_reg[NOVA_PARK_REGISTRY_BUCKETS];

static inline size_t _nova_park_reg_bucket(NovaFiberQueue* scope, int slot) {
    uintptr_t k = ((uintptr_t)scope >> 6) ^ (uintptr_t)(uint32_t)slot * 0x9E3779B9u;
    k *= (uintptr_t)0x9E3779B97F4A7C15ull;
    return (size_t)(k >> 32) % NOVA_PARK_REGISTRY_BUCKETS;
}

static inline void _nova_park_registry_add(NovaParkNode* n) {
    size_t b = _nova_park_reg_bucket(n->scope, n->slot);
    nova_park_mutex_lock(&_nova_park_reg_mu);
    n->next = _nova_park_reg[b];
    n->linked = true;
    _nova_park_reg[b] = n;
    nova_park_mutex_unlock(&_nova_park_reg_mu);
}

static inline void _nova_park_registry_remove(NovaParkNode* n) {
    size_t b = _nova_park_reg_bucket(n->scope, n->slot);
    nova_park_mutex_lock(&_nova_park_reg_mu);
    n->linked = false;
    NovaParkNode** pp = &_nova_park_reg[b];
    while (*pp && *pp != n) pp = &(*pp)->next;
    if (*pp) *pp = n->next;
    n->next = NULL;
    nova_park_mutex_unlock(&_nova_park_reg_mu);
}

/* Wake by pointer under the registry lock: a fiber leaves its park only
 * through _nova_park_registry_remove, which takes that lock -- so a node
 * still linked names a fiber still inside its wait, and its pointer
 * cannot be stale. */
static inline void _nova_park_registry_wake_node(NovaParkNode* n) {
    NOVA_DWAKE(dw);
    nova_park_mutex_lock(&_nova_park_reg_mu);
    if (n->linked) _nova_dwake_add(&dw, n->co);
    NOVA_DWAKE_EXIT(&_nova_park_reg_mu, &dw, nova_park_mutex_unlock(&_nova_park_reg_mu));
}

/* Wake every node registered under (scope, slot). A no-op when none is:
 * the token is stale and the slot names nobody parked here. */
static inline void _nova_park_registry_wake(NovaFiberQueue* scope, int slot) {
    size_t b = _nova_park_reg_bucket(scope, slot);
    NOVA_DWAKE(dw);
    nova_park_mutex_lock(&_nova_park_reg_mu);
    for (NovaParkNode* n = _nova_park_reg[b]; n; n = n->next)
        if (n->scope == scope && n->slot == slot) _nova_dwake_add(&dw, n->co);
    NOVA_DWAKE_EXIT(&_nova_park_reg_mu, &dw, nova_park_mutex_unlock(&_nova_park_reg_mu));
}

static inline NovaTuple_WakeToken nova_fn_fiber_wake_token(void) {
    return (NovaTuple_WakeToken){
        (nova_int)(intptr_t)_nova_active_scope,
        (nova_int)_nova_active_slot };
}

static inline nova_unit nova_fn_fiber_wake_raw(nova_int scope_p, nova_int slot) {
    if (scope_p == 0 || slot < 0) return NOVA_UNIT;
    _nova_park_registry_wake((NovaFiberQueue*)(intptr_t)scope_p, (int)slot);
    return NOVA_UNIT;
}

typedef struct {
    NovaClosBase*    pred;        /* user readiness closure */
    NovaFiberQueue*  scope;
    int              slot;
    int              mark;        /* wait mark for cancel detection */
    NovaParkNode     node;        /* this wait in the wake registry */
    uv_timer_t       timer;       /* armed only when has_deadline */
    nova_atomic_int  outcome;     /* NOVA_WAIT_*: the one outcome word */
    nova_bool        has_deadline;
    /* Heap only when has_deadline: the timer handle must stay valid until
     * the owning loop runs the deferred close (possibly after the call
     * returns). Without a deadline the ctx lives on the stack. */
} NovaFiberParkCtx;

/* Deadline fire, on the timer's own loop thread. It takes the outcome
 * word while the wait is still PENDING (CAS): a fiber that reads the word
 * TIMEOUT (acquire) is woken by this side. When the fiber already wrote
 * its word the CAS fails and the callback owns nothing more -- no wake,
 * no other touch. The callback always runs on the loop thread before the
 * deferred close that frees the ctx. */
static void _nova_fiber_park_dl_cb(uv_timer_t* h) {
    NovaFiberParkCtx* c = (NovaFiberParkCtx*)h->data;
    /* Test door (Vela W1): a fixture may wait for this event. Inert unless
     * a fixture armed it. */
    _nova_test_park_door_deadline_fire();
    int32_t pending = NOVA_WAIT_PENDING;
    if (!__atomic_compare_exchange_n(&c->outcome, &pending, NOVA_WAIT_TIMED_OUT,
                                     false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) return;
    /* By pointer, under the registry lock: never by the slot, which the
     * fiber may have given back already (registry 221.1, park core: a
     * timer firing into a slot the next fiber of the queue holds). */
    _nova_park_registry_wake_node(&c->node);
}

static void _nova_fiber_park_dl_close_cb(uv_handle_t* h) {
    /* The last user of the heap ctx: libuv guarantees no more timer
     * callbacks once the close is initiated on the owning loop. */
    nova_free_uncollectable(h->data);
}

/* The readiness predicate handed to nova_sched_park_until: user
 * readiness OR deadline OR cancel — any of them ends the park, the
 * caller classifies afterwards. */
static nova_bool _nova_fiber_park_ready(void* p) {
    NovaFiberParkCtx* c = (NovaFiberParkCtx*)p;
    if (((nova_bool (*)(void*))c->pred->fn)(c->pred->env)) return true;
    if (c->has_deadline &&
        __atomic_load_n(&c->outcome, __ATOMIC_ACQUIRE) == NOVA_WAIT_TIMED_OUT) return true;
    if (nova_sync_cancel_scope()) return true;
    return nova_cancel_mask_load(mco_running()) == 0 &&
           nova_sched_wait_interrupted(c->scope, c->slot, c->mark);
}

/* Returns 0 = woken (user predicate true), 1 = timed out. A scope cancel
 * throws (the Condvar.wait shape); it does not return. */
static inline nova_int nova_fn_fiber_park_until_ns(NovaClosBase* pred,
                                                   nova_int timeout_ns) {
    mco_coro* co = mco_running();
    if (!co) {
        nv_panic(nova_str_from_cstr(
            "fiber_park_until: not a fiber — nothing to park"));
    }
    nova_bool has_dl = timeout_ns >= 0;
    NovaFiberParkCtx  stack_ctx;
    NovaFiberParkCtx* c = has_dl
        ? (NovaFiberParkCtx*)nova_alloc_uncollectable(sizeof(NovaFiberParkCtx))
        : &stack_ctx;
    memset(c, 0, sizeof(*c));
    c->pred  = pred;
    c->scope = _nova_active_scope;
    c->slot  = _nova_active_slot;
    c->mark  = nova_sched_wait_mark(c->scope, c->slot);
    c->has_deadline = has_dl;
    __atomic_store_n(&c->outcome, NOVA_WAIT_PENDING, __ATOMIC_RELAXED);
    /* The node goes into the registry BEFORE the first predicate check:
     * a wake that finds the node publishes its state before it takes the
     * registry lock, and the predicate is read after the node is linked
     * (the Dekker order; registry No.656). */
    c->node.scope = c->scope;
    c->node.slot  = c->slot;
    c->node.co    = co;
    c->node.next  = NULL;
    c->node.linked = false;
    _nova_park_registry_add(&c->node);
    if (has_dl) {
        uv_loop_t* loop = nova_current_loop();
        int rc = uv_timer_init(loop, &c->timer);
        if (rc != 0) {
            _nova_park_registry_remove(&c->node);
            fprintf(stderr, "nova: fiber_park_until: uv_timer_init failed: %s\n",
                    uv_strerror(rc));
            abort();
        }
        c->timer.data = c;
        uint64_t ms = ((uint64_t)timeout_ns + 999999u) / 1000000u;
        if (ms < 1) ms = 1;
        rc = nova_timer_start_rel(&c->timer, _nova_fiber_park_dl_cb, ms);
        if (rc != 0) {
            _nova_park_registry_remove(&c->node);
            fprintf(stderr, "nova: fiber_park_until: uv_timer_start failed: %s\n",
                    uv_strerror(rc));
            abort();
        }
    }
    nova_bool woken = false;
    nova_bool timed_out = false;
    /* The cancel to throw once the timer is retired (see the retire below). */
    NovaFiberQueue* cancel_scope = NULL;
    nova_bool cancel_interrupted = false;
    for (;;) {
        nova_sched_park_until(c->scope, c->slot, _nova_fiber_park_ready, c);
        /* Classify. User readiness wins over a simultaneous timeout/cancel:
         * the value is there, take it. */
        woken = ((nova_bool (*)(void*))pred->fn)(pred->env);
        /* The deadline is read before the retire decides to park again: a
         * timer that fired while this fiber was awake latched nothing
         * that a second park would keep. */
        timed_out = has_dl &&
            __atomic_load_n(&c->outcome, __ATOMIC_ACQUIRE) == NOVA_WAIT_TIMED_OUT;
        if (woken || timed_out) break;
        /* Cancel: same policy as Condvar.wait — a supervised-scope cancel
         * throws its scope's error, an interrupt throws CANCEL, unless the
         * fiber's cancel mask suppresses it. */
        /* The throw is taken after the loop, not here: a deadline timer
         * that is still armed would outlive the unwinding wait, fire into
         * its heap ctx and wake the slot by address -- the slot the next
         * fiber of the queue holds by then (registry 221.1, park core). */
        cancel_scope = nova_sync_cancel_scope();
        if (!cancel_scope) {
            cancel_interrupted =
                nova_sched_wait_interrupted(c->scope, c->slot, c->mark) &&
                nova_cancel_mask_load(mco_running()) == 0;
        }
        if (cancel_scope || cancel_interrupted) break;
        /* [registry 221.1 masked-cancel handoff] Not ready, not timed out,
         * no cancel to observe: park_until returned because its readiness
         * predicate saw the cancel through the mask. That wake carried
         * nothing -- returning 0 here reported the predicate true while it
         * was false. Wait on for the readiness or the deadline. */
    }
    /* The fiber's word. Ready beats the deadline; a deadline the timer
     * already wrote stands unless readiness came after it; otherwise the
     * wait ended by cancel. A timer racing here finds the word taken and
     * writes nothing. */
    {
        int32_t expected = __atomic_load_n(&c->outcome, __ATOMIC_ACQUIRE);
        for (;;) {
            int32_t final = woken ? NOVA_WAIT_GRANTED
                                  : (expected == NOVA_WAIT_TIMED_OUT
                                         ? NOVA_WAIT_TIMED_OUT : NOVA_WAIT_CANCELLED);
            if (__atomic_compare_exchange_n(&c->outcome, &expected, final,
                                            false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) break;
        }
    }
    _nova_park_registry_remove(&c->node);
    if (has_dl) {
        /* The close runs on the timer's own loop, which frees the heap
         * ctx. Last touch of the ctx: safe from any thread
         * (nova_loop_defer_close marshals). */
        nova_loop_defer_close(c->timer.loop, (uv_handle_t*)&c->timer,
                              _nova_fiber_park_dl_close_cb);
    }
    if (cancel_scope) nova_sync_throw_cancel(cancel_scope);
    if (cancel_interrupted) {
        nova_sched_wait_cancelled(NULL);
    }
    if (woken) return 0;
    return 1;
}

#ifdef __cplusplus
}
#endif

#endif /* NOVA_RT_SYNC_PRIMITIVES_H */
