#ifndef NOVA_RT_ALLOC_H
#define NOVA_RT_ALLOC_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* GC interface — единственная точка контакта кодогенератора с памятью.
 * Реализация в alloc.c. Для смены GC — меняется только alloc.c.
 *
 * CONTRACT: nova_alloc MUST return zeroed memory. Codegen assumes zero-init
 * (record/closure/spawn-context fields are set by named assignment only;
 * unset fields must not contain garbage). All implementations must satisfy
 * this: alloc.c uses calloc, alloc_rc.c uses malloc+memset, alloc_boehm.c
 * relies on GC_malloc (Boehm API guarantee). */

void  nova_gc_init(void);
void  nova_gc_shutdown(void);
void* nova_alloc(size_t size);
void  nova_retain(void* ptr);
void  nova_release(void* ptr);

/* Plan 83.4.5.8 (2026-05-24): uncollectable allocation для cross-thread
 * объектов которые могут стать GC-unreachable между write и read despite
 * conceptual reachability (Boehm conservative scan miss). Manually freed
 * via nova_free_uncollectable.
 *
 * Use case: SpawnCtx под armed M:N — main thread alloc'ит + write'ит
 * fields, worker thread читает; promise GC-reachability через
 * `co->user_data` в arena-rooted memory empirically fails on Windows
 * (entire struct reads as zero). Uncollectable обходит race полностью.
 *
 * CONTRACT: nova_alloc_uncollectable MUST return zeroed memory (same
 * как nova_alloc). Caller MUST explicitly free через nova_free_uncollectable
 * чтобы избежать leak.
 *
 * Under Boehm: GC_malloc_uncollectable — внутренне tracked but не подверг
 * sweep. Memory persists until explicit GC_free.
 * Under malloc backend: identical to nova_alloc + free.
 * Under RC backend: identical to nova_alloc + nova_release. */
void* nova_alloc_uncollectable(size_t size);
void  nova_free_uncollectable(void* ptr);

/* Plan 152.4: register a static-storage pointer range [lo, hi) as a GC root.
 *
 * Module-level `ro NAME = EXPR` lazy-static globals store their value in a
 * file-scope `static T* _value;`. The Boehm backend runs with GC_set_no_dls(1)
 * (alloc_boehm.c) which, together with the Windows data-segment registration,
 * does NOT scan the program's static/BSS data — so such a static pointer is
 * NOT a GC root and its object is collected under memory pressure (latent until
 * a lazy-static held a large GC graph — the Unicode tables). The lazy-const
 * getter calls this once to register its storage cell as a root.
 *
 * Under malloc/RC backends: no-op (nothing is collected).
 *
 * On Linux the range also enters the registry of alloc_boehm.c (221.1 №TBD),
 * which nova_gc_push_registered_roots scans on every collection: the
 * incremental collector misses the last page of an unaligned range. The
 * range [lo, hi): every root of the runtime and of the generated code comes
 * through here, and the runtime does not define GC_add_roots of the
 * collector, so it links with a shared or a static libgc. */
void  nova_gc_add_root(void* lo, void* hi);

/* Push every range of that registry into the mark phase. Called by the
 * push_other_roots callback of fiber_arena.c only; Linux and Boehm only. */
#if defined(__linux__)
void  nova_gc_push_registered_roots(void);
#endif

/* 221.1 №1420: pin `p` and its whole object graph for the rest of the process;
 * returns `p`. For an object whose only other reference is a thread-local slot
 * -- Boehm does not scan TLS under GC_set_no_dls(1), so without the pin the
 * first collection frees it. Never released: call it once per (thread, object),
 * not per call. Under malloc: returns `p` unchanged. */
void* nova_gc_pin(void* p);

/* Instrumentation — available in all alloc implementations.
 * nova_gc_alloc_count : total allocations since nova_gc_init
 * nova_gc_free_count  : total frees/releases since nova_gc_init
 * nova_gc_live_count  : alloc_count - free_count (currently live objects)
 * nova_gc_reset_stats : zero all counters (for per-test isolation)
 */
size_t nova_gc_alloc_count(void);
size_t nova_gc_free_count(void);
size_t nova_gc_live_count(void);
void   nova_gc_reset_stats(void);

/* Plan 32: GC introspection API exposed to Nova via std.runtime.gc.
 * nova_gc_heap_size  : текущий размер heap в bytes (0 под malloc — honest sentinel)
 * nova_gc_collect    : принудительный сбор (no-op под malloc)
 * nova_gc_last_pause_ns : Plan 57.C.2 — длительность последнего collect-цикла
 *                          в наносекундах (0 под malloc; under Boehm — измеряется
 *                          через monotonic timer вокруг GC_gcollect). */
size_t   nova_gc_heap_size(void);
void     nova_gc_collect(void);
uint64_t nova_gc_last_pause_ns(void);

/* Plan 44.2 Этап 3: fiber arena introspection — std.runtime.fibers.
 *
 * На Windows (NOVA_FIBER_ARENA_ENABLED=0) все вернут 0 — honest sentinel
 * «arena не активна, fiber stacks идут через calloc-путь».
 * На Linux/macOS отражают per-thread arena stats. */
size_t nova_fibers_virtual_reserved(void);  /* bytes reserved via mmap */
size_t nova_fibers_slot_count(void);        /* total slots */
size_t nova_fibers_slots_active(void);      /* currently allocated */
size_t nova_fibers_high_water(void);        /* peak concurrent slots */
void   nova_fibers_compact(void);           /* P41-3: batch decay flush */

/* [M-gc-thread-register-duplicate-unregister]: safe explicit thread
 * registration wrapper. Calls GC_register_my_thread (after
 * GC_get_stack_base) and remembers PER-THREAD whether registration
 * succeeded explicitly (GC_SUCCESS). Only a thread whose register call
 * returned GC_SUCCESS may later call GC_unregister_my_thread (gc.h
 * contract); a thread bdwgc already registered implicitly (Windows
 * CreateThread under GC_THREADS) reports GC_DUPLICATE and MUST NOT be
 * explicitly unregistered — doing so corrupts the collector's thread
 * table and crashes later inside the allocator (SIGSEGV in
 * GC_print_free_list / GC_generic_malloc_many).
 * Returns non-zero iff explicitly registered. Under malloc: no-op, 0. */
int    nova_gc_register_my_thread(void);
/* Unregisters the calling thread ONLY if its earlier
 * nova_gc_register_my_thread returned success; otherwise a no-op. */
void   nova_gc_unregister_my_thread(void);

/* №2163: detach the calling thread from the collector across fork+exec.
 * glibc blocks ALL signals (including the GC suspend signal) for the whole
 * fork, and bdwgc's atfork prepare handler (fork_prepare_proc) then takes
 * GC_lock — which a stop-the-world collection holds while waiting for THIS
 * thread's suspend ack: a deadlock the collector resolves ~15 s later by
 * aborting the process ("Signals delivery fails constantly"). An
 * unregistered thread is never signaled, so the collection completes
 * without it and the atfork handler proceeds once GC_lock is free.
 * nova_gc_thread_detach returns non-zero iff the calling thread was
 * explicitly registered and is now detached; pass that token to
 * nova_gc_thread_reattach right after the spawn. Inside the detached
 * window the thread must not touch GC-managed memory (libuv/malloc only).
 * Under malloc: detach is a no-op returning 0, reattach a no-op. */
int    nova_gc_thread_detach(void);
void   nova_gc_thread_reattach(int detached);

#ifdef __cplusplus
}
#endif

#endif /* NOVA_RT_ALLOC_H */
