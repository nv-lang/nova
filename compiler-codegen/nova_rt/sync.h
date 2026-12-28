// SPDX-License-Identifier: MIT OR Apache-2.0
#ifndef NOVA_RT_SYNC_H
#define NOVA_RT_SYNC_H

/* Plan 44.1 Ф.1 (2026-05-12): thread-safety primitives для channel runtime.
 *
 * Tier 1 supported toolchains (Plan 44.1 R3-2):
 *   - Linux x86_64/aarch64 + clang LLVM 15+ (glibc 2.35+)
 *   - Windows x86_64 + clang LLVM 15+
 *   - macOS arm64 + Apple Clang
 *
 * Backend selector:
 *   - Mutex: SRWLOCK (Windows) / os_unfair_lock (macOS) / pthread + adaptive
 *     (Linux). C11 <threads.h> избегаем потому что: VS2019 не имеет
 *     <stdatomic.h>, mingw-w64 не имеет <threads.h>, Apple Clang не имеет
 *     <threads.h> в libc.
 *   - Atomics: __atomic_* GCC/Clang builtins. Identical API на clang/gcc/
 *     Apple Clang. Portable.
 *
 * Под single-thread runtime'ом (Plan 23 не активен): mutex uncontended
 * ≈ atomic CAS, ~5-10 ns. Атомики на x86 = sequenced (no fence cost).
 *
 * Под M:N (Plan 23) — реальная contention + CAS-loop'ы.
 *
 * Memory ordering правила (Plan 44.1 R1 A1):
 *   - `closed`: Release-store / Acquire-load (paired flag+payload).
 *   - `writer_count`: Release-dec + Acquire-fence-on-zero (refcount idiom
 *     как Arc::drop / shared_ptr).
 *   - `fired` CAS: acq_rel/acquire — mutex acquire даёт оставшийся ordering.
 *   - Weak CAS (loop, failure ничего не carry): nova_aint_cas_weak с
 *     release/relaxed-on-failure (Plan 44.1 R2 C7) — на ARM saves a barrier
 *     per failed CAS, на x86 same code.
 */

#include <stdint.h>
#include <stdbool.h>

/* ── Backend selector ──────────────────────────────────────────── */

#if defined(_WIN32)
  #define NOVA_SYNC_BACKEND_WINDOWS 1
  #define WIN32_LEAN_AND_MEAN
  #include <windows.h>
  #include <synchapi.h>
#elif defined(__APPLE__)
  #define NOVA_SYNC_BACKEND_DARWIN 1
  #include <os/lock.h>
#elif defined(__linux__)
  #define NOVA_SYNC_BACKEND_PTHREAD 1
  #include <pthread.h>
#else
  #error "Plan 44.1 Tier 1 unsupported platform"
#endif

/* The POSIX headers come before the first use of anything they declare.
   On Darwin a call to an undeclared function is that function's first use,
   and the SDK declares its libc entry points with an asm label: the label
   can no longer be applied (macOS ARM64, Xcode 16.4: `_time.h:145:
   cannot apply asm label to function after its first use` on nanosleep,
   called by _nova_os_thread_sleep_ns below). Linux shows nothing: glibc
   declares nanosleep without a label. */
#if !defined(_WIN32)
  #include <sched.h>  /* sched_yield */
  #include <time.h>
  #include <errno.h>
  #include <unistd.h>
  #include <sys/syscall.h>
  #if defined(__linux__)
    #include <linux/futex.h>
  #endif
#else
  #include <time.h>   /* struct timespec (UCRT) */
#endif

#ifdef __cplusplus
extern "C" {
#endif

/* ── Mutex ─────────────────────────────────────────────────────── */

#if defined(NOVA_SYNC_BACKEND_WINDOWS)

  typedef SRWLOCK nova_mutex_t;

  static inline void nova_mutex_init(nova_mutex_t* m) {
      InitializeSRWLock(m);
  }
  static inline void nova_mutex_lock(nova_mutex_t* m)   { AcquireSRWLockExclusive(m); }
  static inline void nova_mutex_unlock(nova_mutex_t* m) { ReleaseSRWLockExclusive(m); }
  static inline void nova_mutex_destroy(nova_mutex_t* m) { (void)m; /* SRWLOCK не требует destroy */ }

#elif defined(NOVA_SYNC_BACKEND_DARWIN)

  /* macOS: os_unfair_lock — ~50 ns vs ~20 µs для pthread_mutex_t (R3-5).
   * Plan 44.1 acceptance <50 ns round-trip достижимо только с unfair_lock. */
  typedef os_unfair_lock nova_mutex_t;

  static inline void nova_mutex_init(nova_mutex_t* m) {
      *m = OS_UNFAIR_LOCK_INIT;
  }
  static inline void nova_mutex_lock(nova_mutex_t* m)   { os_unfair_lock_lock(m); }
  static inline void nova_mutex_unlock(nova_mutex_t* m) { os_unfair_lock_unlock(m); }
  static inline void nova_mutex_destroy(nova_mutex_t* m) { (void)m; }

#elif defined(NOVA_SYNC_BACKEND_PTHREAD)

  typedef pthread_mutex_t nova_mutex_t;

  static inline void nova_mutex_init(nova_mutex_t* m) {
      /* Plan 44.1 R3-4: PTHREAD_MUTEX_ADAPTIVE_NP для short critical sections
       * (glibc benchmark: ~55% throughput gain vs NORMAL). */
      #if defined(__GLIBC__) && defined(PTHREAD_MUTEX_ADAPTIVE_NP)
          pthread_mutexattr_t attr;
          pthread_mutexattr_init(&attr);
          pthread_mutexattr_settype(&attr, PTHREAD_MUTEX_ADAPTIVE_NP);
          pthread_mutex_init(m, &attr);
          pthread_mutexattr_destroy(&attr);
      #else
          pthread_mutex_init(m, NULL);  /* PTHREAD_MUTEX_NORMAL */
      #endif
  }
  static inline void nova_mutex_lock(nova_mutex_t* m)    { pthread_mutex_lock(m); }
  static inline void nova_mutex_unlock(nova_mutex_t* m)  { pthread_mutex_unlock(m); }
  static inline void nova_mutex_destroy(nova_mutex_t* m) { pthread_mutex_destroy(m); }

#endif

/* ── Park-handoff mutex (nova_park_mutex_t) ─────────────────────
 *
 * Registry 221.1 (park/wake TSan residual, «Nova_Mutex waiter» class):
 * a fiber that parks inside lock()/wait()/recv() hands its mutex to the
 * scheduler, which releases it AFTER the fiber has switched out
 * (nova_resume_fiber's deferred park-unlock) — the unlock therefore runs
 * on a different thread (and always on a different TSan fiber) than the
 * lock. pthread_mutex_unlock by a non-owner is POSIX-undefined and breaks
 * TSan's mutex clock: one «unlock of an unlocked mutex (or by a wrong
 * thread)» report poisons the mutex, after which every field the mutex
 * genuinely guards reports as a phantom race despite both sides holding
 * it. An atomic word keeps the cross-thread release DEFINED and
 * TSan-visible; the CAS-acquire / store-release pair carries exactly the
 * edges the park protocol already assumes (enqueue-under-mu → waker's
 * reads-under-mu). Uncontended cost ≈ pthread ADAPTIVE (one CAS each
 * way). The contended path is bounded (rule В4 of
 * docs/dev/mn-coding-conventions.md §16): a fixed number of CAS attempts,
 * then the OS thread sleeps on the word (futex / WaitOnAddress; a poll
 * in 50 us steps where the platform has no public word wait, see
 * _nova_os_wait) until the release wakes it — hold times under these mutexes are short
 * queue operations, and fiber waiters park instead of contending on the
 * word at all.
 *
 * Used ONLY by the park-integrated primitives (sync_primitives.h,
 * sync_semaphore.h, sync_countdown_latch.h, sync_condvar.h,
 * sync_barrier.h, channels.h, codegen-emitted OnceCell[T]); plain
 * thread-local mutexes (runtime.c wake_mu/_init_mu, eventloop queues)
 * keep pthread/SRWLOCK.
 *
 * Every Tier-1 toolchain compiles this path: GCC/Clang have the __atomic
 * builtins, MSVC gets them from nova_msvc_compat.h (forced into each TU
 * by the driver, and pulled in here so the header stands on its own). The
 * sleep is the same word wait on every platform (rule 4: a bound, then
 * the kernel). Fallback: a toolchain with neither — a compiler that is
 * neither GNUC nor Clang nor MSVC — aliases the type to nova_mutex_t; the
 * old behavior, formally UB on the handoff path, is preserved there. */

#ifndef NOVA_CPU_YIELD_DEFINED
#define NOVA_CPU_YIELD_DEFINED
/* CPU yield hint: x86 PAUSE / ARM YIELD / Windows YieldProcessor.
 * Reduces bus traffic in OS-thread spin loops. */
static inline void _nova_cpu_yield(void) {
#if defined(_WIN32)
    YieldProcessor();
#elif defined(__aarch64__) || defined(__arm64__)
    __asm__ volatile("yield" ::: "memory");
#elif defined(__x86_64__) || defined(__i386__)
    __asm__ volatile("pause" ::: "memory");
#endif
}
#endif

#if defined(__GNUC__) || defined(__clang__) || defined(_MSC_VER)

#if defined(_MSC_VER) && !defined(__clang__)
  #include "nova_msvc_compat.h"   /* __atomic_* builtins for cl.exe */
#endif

#if defined(_WIN32) && defined(_MSC_VER)
  /* Both cl.exe and Clang targeting the MSVC ABI need the import library. */
  /* WaitOnAddress / WakeByAddressSingle live in synchronization.lib, not in
   * kernel32.lib (checked with dumpbin on SDK 10.0.26100.0): the linker
   * reports LNK2019 without it. The driver adds no extra libs, so the
   * header asks for its own (the precedent is bcrypt.lib in runtime.c). */
  #pragma comment(lib, "synchronization.lib")
#endif

/* Sleep the calling OS thread for `ns` nanoseconds (the tick of a test
 * door's hold). Windows Sleep() takes whole milliseconds. */
static inline void _nova_os_thread_sleep_ns(int64_t ns) {
#if defined(_WIN32)
    Sleep((DWORD)((ns + 999999LL) / 1000000LL));
#else
    struct timespec tick;
    tick.tv_sec  = (time_t)(ns / 1000000000LL);
    tick.tv_nsec = (long)(ns % 1000000000LL);
    nanosleep(&tick, NULL);
#endif
}

/* The tick of a test door's hold, and the number of ticks a hold of
 * `total_ns` is allowed: a door polls its release once per tick and gives
 * up after that many (rule 4: the hold is bounded). POSIX sleeps 50 us a
 * tick; Windows Sleep() takes whole milliseconds, so a door there takes
 * fewer, longer ticks -- the hold's total bound is the same. */
#if defined(_WIN32)
  #define NOVA_TEST_DOOR_TICK_NS 1000000LL
#else
  #define NOVA_TEST_DOOR_TICK_NS 50000LL
#endif
#define NOVA_TEST_DOOR_TICKS(total_ns) ((int64_t)(total_ns) / NOVA_TEST_DOOR_TICK_NS)

#include "test_park_door.h"  /* the release's test door, point 7 */

/* 0 (the default): the test doors of this header are compiled in -- a
 * corpus fixture is an ordinary release binary, and park_door_arm(7) is how
 * spec_tests/conformance/standalone/park_mutex_unlock_late_sleeper.nv opens
 * the window of the release. 1: a build for a product that wants no test
 * code at all compiles the door out. The doors of the other headers are
 * not under this switch. */
#ifndef NOVA_RT_NO_TEST_DOORS
#define NOVA_RT_NO_TEST_DOORS 0
#endif

/* ── OS thread wait (rule В4: "after a bound the thread yields") ─────
 *
 * The two platform calls every bounded wait in the sync layer ends in. A
 * word on the waiter's own record is the only shared state: the sleeper
 * blocks in the kernel while the word still holds `expected`, the waker
 * stores a new value and wakes the word. No OS mutex is involved on
 * purpose — a park mutex may be released by a thread other than the one
 * that took it (the deferred park-unlock), which pthread_mutex leaves
 * undefined and TSan reports.
 *
 *   Linux   futex(FUTEX_WAIT_PRIVATE / FUTEX_WAKE_PRIVATE)
 *   Windows WaitOnAddress / WakeByAddressSingle
 *   Darwin  none from the public SDK: __ulock_wait / __ulock_wake are
 *           private libsystem_platform entry points (no <sys/ulock.h> in
 *           the SDK), and a private symbol may not be declared by hand.
 *           Darwin takes the poll.
 * A platform with none of these sleeps in bounded steps instead
 * (`_nova_os_wait` polls with nanosleep until the word changes or the
 * relative timeout passes). The poll keeps the three properties every
 * caller relies on: the word is re-read after every step (a wake that
 * lands between two steps is seen at the next one -- never lost); every
 * step sleeps, so a blocked thread costs a wakeup per 50 us, not a busy
 * loop (measured with the poll forced on Linux: 4.6 % of a core for a
 * thread blocked 400 ms, under the 10 % of thread_waiter_bounded.nv);
 * and the deadline is kept by the clock, so the wait ends within one
 * step of it, late, never early. What it does not give is a wake's
 * latency: up to one step (the native calls return at once). */

#define NOVA_OS_WAIT_NATIVE_LINUX   1
#define NOVA_OS_WAIT_NATIVE_WINDOWS 2
#define NOVA_OS_WAIT_NATIVE_POLL    0

/* The poll's step, in nanoseconds: 50 us, the tick of the test doors. It
 * is what a step sleeps, and the only literal of the poll arm: the first
 * poll slept `50 * 1000` ns and charged `50000000` ns against the
 * deadline, and a timed wait came back a thousand steps early (caught
 * with the poll forced on Linux by spec_tests/conformance/standalone/
 * thread_waiter_bounded.nv, lock_for). Charging the true step was no
 * better: a 50 us sleep takes about twice that, and 100 ms came back
 * after 200 -- the deadline is now read off the clock, not counted.
 * Guard: scripts/guards/check-rt-wait-portability.py, part D. */
#define NOVA_OS_WAIT_POLL_STEP_NS 50000LL

#if defined(_WIN32)
  #define NOVA_OS_WAIT_NATIVE NOVA_OS_WAIT_NATIVE_WINDOWS
#elif defined(__linux__) && defined(SYS_futex)
  #define NOVA_OS_WAIT_NATIVE NOVA_OS_WAIT_NATIVE_LINUX
#else
  #define NOVA_OS_WAIT_NATIVE NOVA_OS_WAIT_NATIVE_POLL
#endif

#if NOVA_OS_WAIT_NATIVE == NOVA_OS_WAIT_NATIVE_POLL
/* The clock of the poll's deadline. */
static inline int64_t _nova_wait_clock_ns(void) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return (int64_t)now.tv_sec * 1000000000LL + now.tv_nsec;
}
#endif

typedef struct { int32_t v; } nova_park_mutex_t;

/* Sleep on `addr` (an int32_t) while it holds `expected`. `rel` is a
 * relative timeout (NULL = no deadline). Returns true when the word
 * changed (or the sleep was interrupted), false when the deadline passed
 * with the word unchanged. Never returns before the word is re-read by the
 * caller: a wake that landed before the sleep is not lost, the kernel (or
 * the poll) sees the new value at once. */
static inline bool _nova_os_wait(const int32_t* addr, int32_t expected,
                                      const struct timespec* rel) {
#if NOVA_OS_WAIT_NATIVE == NOVA_OS_WAIT_NATIVE_LINUX
    long rc = syscall(SYS_futex, (int32_t*)addr, FUTEX_WAIT_PRIVATE,
                      expected, rel, NULL, 0);
    if (rc == 0) return true;
    if (errno == ETIMEDOUT) return false;
    /* EAGAIN: the word already changed. EINTR: a signal. Anything else
     * (an unexpected kernel error) must not turn into a busy loop. */
    if (errno != EAGAIN && errno != EINTR) {
        struct timespec tick = { 0, 50 * 1000 };
        nanosleep(&tick, NULL);
    }
    return true;
#elif NOVA_OS_WAIT_NATIVE == NOVA_OS_WAIT_NATIVE_WINDOWS
    /* The Windows call takes a relative timeout in milliseconds. */
    DWORD ms = INFINITE;
    if (rel) {
        int64_t ns = (int64_t)rel->tv_sec * 1000000000LL + rel->tv_nsec;
        ms = (DWORD)((ns + 999999LL) / 1000000LL);
        if (ms == 0) ms = 1;
    }
    return WaitOnAddress((volatile VOID*)addr, (PVOID)&expected,
                         sizeof(int32_t), ms) ? true : false;
#else  /* the poll: one step at a time, the deadline kept by the clock */
    int64_t deadline_ns = 0;
    if (rel) {
        deadline_ns = _nova_wait_clock_ns()
                    + (int64_t)rel->tv_sec * 1000000000LL + rel->tv_nsec;
    }
    for (;;) {
        if (__atomic_load_n(addr, __ATOMIC_ACQUIRE) != expected) return true;
        int64_t step_ns = NOVA_OS_WAIT_POLL_STEP_NS;
        if (rel) {
            int64_t left_ns = deadline_ns - _nova_wait_clock_ns();
            /* The word is unchanged and the deadline has passed. */
            if (left_ns <= 0) return false;
            if (left_ns < step_ns) step_ns = left_ns;
        }
        /* A step is slept out in full: a signal may cut nanosleep short (it
         * then reports the rest), and the rest is slept too. The next step
         * is cut to what the clock says is left, so the wait ends within
         * one step of its deadline. */
        struct timespec tick = { (time_t)(step_ns / 1000000000LL),
                                 (long)(step_ns % 1000000000LL) };
        while (nanosleep(&tick, &tick) != 0 && errno == EINTR &&
               (tick.tv_sec > 0 || tick.tv_nsec > 0)) {
        }
    }
#endif
}

/* Wake one sleeper on `addr`. */
static inline void _nova_os_wake(int32_t* addr) {
#if NOVA_OS_WAIT_NATIVE == NOVA_OS_WAIT_NATIVE_LINUX
    syscall(SYS_futex, addr, FUTEX_WAKE_PRIVATE, 1, NULL, NULL, 0);
#elif NOVA_OS_WAIT_NATIVE == NOVA_OS_WAIT_NATIVE_WINDOWS
    WakeByAddressSingle((PVOID)addr);
#else
    (void)addr;   /* the poll reads the word; there is nobody to wake */
#endif
}

/* A per-waiter word a non-fiber (OS thread) waiter sleeps on. 0 = waiting,
 * 1 = released. The waiter resets it before it links its record; whoever
 * unlinks the record under the primitive's lock stores 1 and wakes. */
typedef struct { int32_t v; } NovaThreadWait;

#define NOVA_THREAD_WAIT_ATTEMPTS 32

static inline void _nova_thread_wait_reset(NovaThreadWait* w) {
    __atomic_store_n(&w->v, 0, __ATOMIC_RELAXED);
}

static inline void _nova_thread_wait_signal(NovaThreadWait* w) {
    __atomic_store_n(&w->v, 1, __ATOMIC_RELEASE);
    _nova_os_wake(&w->v);
}

/* Block the calling OS thread until the word is released or `timeout_ns`
 * pass (a negative timeout: no deadline). Returns true: released. False:
 * the deadline passed with the word still 0. A bounded number of plain
 * attempts first (rule В4), then the kernel. */
static inline bool _nova_thread_wait_wait(NovaThreadWait* w, int64_t timeout_ns) {
    for (int attempt = 0; attempt < NOVA_THREAD_WAIT_ATTEMPTS; attempt++) {
        if (__atomic_load_n(&w->v, __ATOMIC_ACQUIRE) == 1) return true;
    }
    for (;;) {
        struct timespec rel;
        struct timespec* prel = NULL;
        if (timeout_ns >= 0) {
            if (timeout_ns == 0) return __atomic_load_n(&w->v, __ATOMIC_ACQUIRE) == 1;
            rel.tv_sec = (time_t)(timeout_ns / 1000000000LL);
            rel.tv_nsec = (long)(timeout_ns % 1000000000LL);
            prel = &rel;
        }
        if (__atomic_load_n(&w->v, __ATOMIC_ACQUIRE) == 1) return true;
        if (!_nova_os_wait(&w->v, 0, prel)) return false;
        if (__atomic_load_n(&w->v, __ATOMIC_ACQUIRE) == 1) return true;
        if (timeout_ns >= 0) return false;
    }
}

#define NOVA_PMUTEX_SPIN_ATTEMPTS 64

/* Test door, point 7 (NOVA_TEST_PARK_DOOR_PMUTEX_UNLOCK): the hook of the
 * release. Declared here, defined in runtime.c -- it reads the running
 * fiber, which this header does not know. Inert unless a fixture armed the
 * point (one relaxed load of the door's word per release). */
void _nova_test_park_mutex_unlock_door(int32_t* v);

static inline void nova_park_mutex_init(nova_park_mutex_t* m) {
    __atomic_store_n(&m->v, 0, __ATOMIC_RELAXED);
}
/* Rule В4: a BOUNDED number of attempts, then the OS thread sleeps until
 * the holder releases. The word: 0 free, 1 held, 2 held and somebody is
 * sleeping on it (Drepper, "Futexes Are Tricky", part 2). The handoff to
 * a sleeper stays cross-thread: release is a store-release whoever makes
 * it, and the sleeper's exchange is the acquire that pairs with it. */
static inline void nova_park_mutex_lock(nova_park_mutex_t* m) {
    int32_t expected = 0;
    for (int attempt = 0; attempt < NOVA_PMUTEX_SPIN_ATTEMPTS; attempt++) {
        if (__atomic_compare_exchange_n(&m->v, &expected, 1, false,
                                        __ATOMIC_ACQUIRE, __ATOMIC_RELAXED)) {
            return;
        }
        expected = 0;
    }
    /* Bound exhausted: publish "somebody sleeps on it", then sleep while
     * the word is not free. */
    int32_t cur = __atomic_exchange_n(&m->v, 2, __ATOMIC_ACQUIRE);
    while (cur != 0) {
        _nova_os_wait(&m->v, 2, NULL);
        cur = __atomic_exchange_n(&m->v, 2, __ATOMIC_ACQUIRE);
    }
}
/* THE release, and why it is an exchange and not a store (wait rule В2
 * read through rule В4: a wake may not be lost on any exit of a wait).
 *
 * The exchange is the one place that learns whether a sleeper published
 * on the word. A release written as "read the word; if nobody sleeps,
 * store 0" has a hole, and the park core's test door (point 7) holds it
 * open for the fixture park_mutex_unlock_late_sleeper:
 *
 *   releaser                       late sleeper
 *   read: 1 (nobody sleeps)
 *                                  spin attempts spent: exchange(word, 2)
 *                                  FUTEX_WAIT(word == 2)
 *   store: 0      <- wipes the "2"
 *
 * The sleeper is in the kernel, the word is free, nobody will ever wake
 * it: the next lock of the same mutex takes it, and the sleeper hangs for
 * good. A re-read of a waiter count after the store does not close the
 * hole: "store, then load" is the one order a processor may invert (the
 * store buffer), so the releaser can read the old count and miss the
 * sleeper; closing it takes a seq_cst fence between its store and its
 * load, which on x86 is `mfence` -- measured dearer than this exchange
 * (docs/dev/hunts/vela/2026-12-09-cx8-fibers-unlock-cost.md). The
 * exchange is the cheapest seq_cst store the machine has, and it already
 * carries the answer. Carrier: spec_tests/conformance/standalone/
 * park_mutex_unlock_late_sleeper.nv.
 *
 * The door sits AFTER the last read the release consults and BEFORE its
 * write: a release that decides from a read first keeps the door between
 * that read and its write, or the fixture proves nothing. */
static inline void nova_park_mutex_unlock(nova_park_mutex_t* m) {
#if !NOVA_RT_NO_TEST_DOORS
    /* The test door of point 7: one relaxed load, on the slow paths only --
     * since the state word (Vela X3) the fast paths of Mutex and Semaphore
     * do not release a park mutex at all. A build that defines
     * NOVA_RT_NO_TEST_DOORS=1 has no door and no load; its carriers cannot
     * run (park_door_arm(7) then reports nothing, and the fixture fails on
     * its deadline). */
    if (__atomic_load_n(&_nova_test_park_door_state.armed, __ATOMIC_RELAXED) ==
            NOVA_TEST_PARK_DOOR_PMUTEX_UNLOCK) {
        _nova_test_park_mutex_unlock_door(&m->v);
    }
#endif
    int32_t cur = __atomic_exchange_n(&m->v, 0, __ATOMIC_RELEASE);
    if (cur > 1) _nova_os_wake(&m->v);
}
static inline void nova_park_mutex_destroy(nova_park_mutex_t* m) { (void)m; }

#else  /* no __atomic builtins — see fallback note above */

typedef nova_mutex_t nova_park_mutex_t;
#define nova_park_mutex_init    nova_mutex_init
#define nova_park_mutex_lock    nova_mutex_lock
#define nova_park_mutex_unlock  nova_mutex_unlock
#define nova_park_mutex_destroy nova_mutex_destroy

#endif

/* ── Atomic primitives via __atomic_* builtins ──────────────────
 *
 * Portable across clang/gcc/Apple Clang. Identical API.
 * Memory orders mapped to __ATOMIC_* constants:
 *   acquire  → __ATOMIC_ACQUIRE
 *   release  → __ATOMIC_RELEASE
 *   acq_rel  → __ATOMIC_ACQ_REL
 *   relaxed  → __ATOMIC_RELAXED
 *   seq_cst  → __ATOMIC_SEQ_CST
 */

typedef int32_t  nova_atomic_int;
typedef bool     nova_atomic_bool;
typedef intptr_t nova_atomic_intptr;

/* int operations */

static inline void nova_aint_init(volatile nova_atomic_int* p, int32_t v) {
    __atomic_store_n(p, v, __ATOMIC_RELAXED);
}

static inline int32_t nova_aint_load(const volatile nova_atomic_int* p) {
    return __atomic_load_n(p, __ATOMIC_ACQUIRE);
}

static inline void nova_aint_store(volatile nova_atomic_int* p, int32_t v) {
    __atomic_store_n(p, v, __ATOMIC_RELEASE);
}

static inline int32_t nova_aint_inc(volatile nova_atomic_int* p) {
    return __atomic_fetch_add(p, 1, __ATOMIC_ACQ_REL);
}

/* R1 A1: Release-decrement (NOT acq_rel) — refcount idiom.
 * Only the thread that drove count to zero MUST issue
 * atomic_thread_fence(Acquire) before reading owned data. */
static inline int32_t nova_aint_fetch_sub_release(volatile nova_atomic_int* p) {
    return __atomic_fetch_sub(p, 1, __ATOMIC_RELEASE);
}

/* Convenience: acquire fence для refcount-zero path. */
static inline void nova_thread_fence_acquire(void) {
    __atomic_thread_fence(__ATOMIC_ACQUIRE);
}

/* Plan 103.1 Ф.2: release/acq_rel/seq_cst fence helpers — симметрично
 * nova_thread_fence_acquire. Используются в nova_fn_fence (MemOrdering
 * dispatch) и доступны для ordering-aware рантайм-хелперов в 103.2+. */
static inline void nova_thread_fence_release(void) {
    __atomic_thread_fence(__ATOMIC_RELEASE);
}

static inline void nova_thread_fence_acq_rel(void) {
    __atomic_thread_fence(__ATOMIC_ACQ_REL);
}

static inline void nova_thread_fence_seq_cst(void) {
    __atomic_thread_fence(__ATOMIC_SEQ_CST);
}

/* Strong CAS: returns true on success (desired stored), false on failure
 * (expected обновлён до current). Use для one-shot CAS — например
 * SelectWaiter.fired transition 0→1 в wake helper iteration. */
static inline bool nova_aint_cas(volatile nova_atomic_int* p,
                                  int32_t* expected, int32_t desired) {
    return __atomic_compare_exchange_n(p, expected, desired,
                                         false,  /* strong */
                                         __ATOMIC_ACQ_REL,
                                         __ATOMIC_ACQUIRE);
}

/* Weak CAS с release/relaxed-on-failure (Plan 44.1 R2 C7).
 * Используется в loop где failure не carry data — на ARM saves DMB per
 * failed iteration. На x86 emit identical code. */
static inline bool nova_aint_cas_weak_release(volatile nova_atomic_int* p,
                                                int32_t* expected, int32_t desired) {
    return __atomic_compare_exchange_n(p, expected, desired,
                                         true,  /* weak */
                                         __ATOMIC_RELEASE,
                                         __ATOMIC_RELAXED);
}

/* bool operations */

static inline void nova_abool_init(volatile nova_atomic_bool* p, bool v) {
    __atomic_store_n(p, v, __ATOMIC_RELAXED);
}

static inline bool nova_abool_load(const volatile nova_atomic_bool* p) {
    return __atomic_load_n(p, __ATOMIC_ACQUIRE);
}

static inline void nova_abool_store(volatile nova_atomic_bool* p, bool v) {
    __atomic_store_n(p, v, __ATOMIC_RELEASE);
}

/* pointer operations (Plan 44.5 Layer 5) — для cross-worker first_error
 * propagation через атомарный first-writer-wins CAS. */

typedef const void* nova_atomic_ptr;

static inline void nova_aptr_init(volatile nova_atomic_ptr* p, const void* v) {
    __atomic_store_n((const void**)p, v, __ATOMIC_RELAXED);
}

static inline const void* nova_aptr_load(const volatile nova_atomic_ptr* p) {
    return __atomic_load_n((const void**)p, __ATOMIC_ACQUIRE);
}

/* Strong CAS на pointer: returns true on success, false on failure
 * (expected обновляется текущим значением). Acq_rel на успехе, acquire
 * на failure — стандартный pattern для one-shot first-writer-wins. */
static inline bool nova_aptr_cas(volatile nova_atomic_ptr* p,
                                  const void** expected,
                                  const void* desired) {
    return __atomic_compare_exchange_n((const void**)p, expected, desired,
                                         false,  /* strong */
                                         __ATOMIC_ACQ_REL,
                                         __ATOMIC_ACQUIRE);
}

/* ── Cache-line size (Plan 44.1 R2 C5) ───────────────────────────── */

/* x86_64: 64 bytes. ARM big cores: 128 bytes. Default to 64 для bootstrap;
 * Plan 23 может tune через runtime detection. */
#if defined(__aarch64__) || defined(__arm64__)
  #define NOVA_CACHELINE_SIZE 128
#else
  #define NOVA_CACHELINE_SIZE 64
#endif

#ifdef __cplusplus
}
#endif

#endif /* NOVA_RT_SYNC_H */
