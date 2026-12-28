// SPDX-License-Identifier: MIT OR Apache-2.0
/* Plan 44 (M:N Этап 0, 2026-05-13) — multi-thread runtime impl.
 *
 * Vela — M:N-движок конкурентности Nova; этот файл — планировщик (worker-
 * потоки, per-worker libuv-loop). Бренд-имя рантайма — docs/dev/naming-conventions.md
 * §1.2, план 224 (идентификаторы/ABI не переименованы).
 *
 * Minimal proof of concept:
 *   - N worker OS threads (uv_thread_create).
 *   - Each worker: own libuv loop, own scope, mutex-protected push queue.
 *   - Spawn round-robin (Chase-Lev deque — Этап 1).
 *   - Cross-worker wake via uv_async_send.
 *
 * Не использовать без явного nova_runtime_init() вызова — bootstrap
 * default остаётся single-thread.
 */

/* Include umbrella для правильного ordering (fibers.h → nova_sched.h → ...). */
#include "nova_rt.h"
#include "runtime.h"
#include "diag656.h"
#include "driver.h"  /* Plan 83.11 Ф.2: centralized I/O driver */

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <limits.h>
#ifndef _WIN32
#include <signal.h>  /* №664: SIG_IGN для SIGPIPE в nova_runtime_init */
#endif

#ifndef NOVA_USE_LIBUV
#  error "Plan 44 requires NOVA_USE_LIBUV — libuv mandatory for M:N"
#endif

#include <uv.h>

/* Plan 44.5 Layer 4+5: Boehm GC_THREADS register per worker.
 * vcpkg bdwgc build.ninja shows -DGC_THREADS in DEFINES — library IS thread-safe.
 * Client must define GC_THREADS too (via test_runner -DGC_THREADS) to expose
 * GC_register_my_thread / GC_allow_register_threads prototypes.
 * Works on all platforms when GC_THREADS defined at compile time. */
#if defined(NOVA_GC_BOEHM)
#  define NOVA_GC_THREADS_REGISTER 1
#  include <gc.h>
#endif

/* ── Worker struct ─────────────────────────────────────────────── */

struct NovaWorker {
    int               id;
    uv_thread_t       thread;
    uv_loop_t         loop;
    uv_async_t        wake_handle;
    /* Plan 83-go-cmn Ф.1: fixed-size inline ring (go1.4 P.runq port) replaces
     * the Chase-Lev deque. Base address stable for the worker's whole life →
     * no realloc/grow race. Owner FIFO get + store-release tail; thieves CAS
     * head (steal-half); overflow spills to _nova_global_runq via schedlink.
     * ~32 KiB inline (sizeof(ptr)*NOVA_RUNQ_CAP). */
    NovaRunq          runq;
    /* scope остаётся для cancellation propagation и fiber bookkeeping —
     * но fiber dispatch идёт через runq. */
    NovaFiberQueue    scope;
    nova_atomic_bool  stop;
    nova_atomic_int   pending_count;
    /* Plan 44.5 Layer 5 park/wake: cross-thread wake queue.
     * Fibers parked on this worker (via dispatch_ready from another worker or
     * timer callbacks) accumulate here under wake_mu; drained at each worker
     * loop iteration before deque pop. */
    nova_mutex_t      wake_mu;
    mco_coro**        wake_pending;
    int               wake_pending_count;
    int               wake_pending_cap;
    /* Rule V8 (stop is a state): fibers this worker's stop tail took off a
     * queue and will never run again (resumed, then parked or yielded).
     * Owner-only plain int; nova_runtime_shutdown reads it after the join. */
    int               stop_abandoned;
    /* Rule V8: 1 once this worker's loop is closed for good. Written by
     * nova_runtime_shutdown under wake_mu, read under the same lock by the
     * publishers that push into wake_pending — the state of the pool is one
     * word, this is its per-worker half that makes "pushed, then the
     * handle closed under the push" impossible. */
    int               stopped;
    /* 221.1 nested-scope-channel-hang: this worker is waiting in step (5) of
     * nova_runtime_worker_pump_scope. Written only by the owner thread; read
     * by the thread a fiber finishes on (_poke_pumping_workers). */
    int               pump_waiting;
    uv_timer_t        pump_timer;
    int               pump_timer_inited;
    /* Rule V7 (the worker sleeps by a rule). `wake_token` — undelivered
     * wake-ups of THIS worker: every publisher adds one BEFORE it signals,
     * the owner takes all of them at the head of each loop pass and once
     * more at the sleep decision, so a signal that arrived after the last
     * drain still forces one more search (the Tokio unpark token / Go
     * note_wakeup). `searching` — 1 while the owner is between "nothing
     * found, searching" and "leaving the search"; it is what keeps
     * `_nsearching` (below) equal to the number of searching workers.
     * Both are written by their owner alone (the token also by senders),
     * read by any thread. `idle_passes` / `recheck_rounds` are the owner's
     * bounded search budget, owner-only plain ints. */
    nova_atomic_int   wake_token;
    nova_atomic_int   searching;
    uint32_t          idle_passes;
    uint32_t          recheck_rounds;
    /* Plan 44.7: preemption. `current_fiber_start` — uv_hrtime() snapshot,
     * записанный worker loop'ом перед mco_resume, обнуляемый после. sysmon
     * thread читает его, и если worker крутит одну fiber'у дольше
     * NOVA_PREEMPT_SLICE_NS — выставляет `preempt_flag = 1`.
     *
     * `preempt_flag` — НЕ снапшот: codegen safepoint (nova_preempt_check)
     * читает его ВЖИВУЮ через TLS-указатель `_nova_preempt_ptr`,
     * выставленный в _worker_main на &w->preempt_flag. Снапшот не годится —
     * worker thread застревает внутри mco_resume на весь CPU-loop и не может
     * перечитать флаг; sysmon выставляет его уже после старта fiber'ы.
     *
     * [M-211-preempt-flag-plain-race] (2026-07-17, TSan-confirmed via
     * Plan 211 mn_smoke — runtime.c:615 write vs runtime.c:1082 write,
     * "as if synchronized via sleep" i.e. NO real happens-before, only
     * incidental ordering from sysmon's 10ms poll): the prior comment here
     * claimed "single producer (sysmon) + single consumer (текущий
     * worker'а fiber), volatile достаточно (Go делает non-atomic write в
     * stackguard0)" — TSan disagrees: sysmon (producer) and the worker's
     * OWN thread (consumer, clearing to 0 in _worker_main + the
     * nova_preempt_check safepoint) are DIFFERENT OS threads with no fence
     * between them, so it is a genuine data race under the C11 memory
     * model even though the field is `volatile` and single-word (volatile
     * prevents compiler reordering/elision, not cross-thread visibility
     * ordering — TSan correctly does not special-case it). Risk in
     * practice is low (worst case: one missed/extra preemption tick,
     * self-corrects on sysmon's next 10ms pass — no correctness impact on
     * fiber scheduling), but it is UB and pollutes TSan output, potentially
     * masking the real [M-211-runq-init-steal-visibility-gap] race in the
     * same run. Fixed by using explicit RELAXED atomics on every read/write
     * site (runtime.c:615/1082/1568/1945, fibers.h nova_preempt_check) —
     * zero cost (RELAXED load/store compiles to the same plain mov as the
     * old volatile access on x86/ARM; ordering between producer and
     * consumer was never required, only that the access itself not be a
     * formal race). `current_fiber_start` — torn-read safe через __atomic_*
     * (sysmon читает, worker пишет), same discipline, already correct. */
    uint64_t          current_fiber_start;  /* __atomic_* accessed */
    volatile int      preempt_flag;         /* __atomic_*(RELAXED) accessed */
    /* Plan 83-go-cmn Ф.4 (safe subset): per-worker scheduler scratch, owner-only
     * (read/written ONLY by this worker's own thread in the find-work loop) →
     * plain, no atomics. steal_rng = xorshift32 state for randomized steal-victim
     * start (avoids all idle workers hammering victim 0 = thundering herd).
     * sched_tick = find-work iteration counter for the 61-tick global-poll
     * fairness (anti-starve global-overflow work behind a busy local ring). */
    uint32_t          steal_rng;
    uint32_t          sched_tick;
    /* Plan 44.7: FIFO-очередь кооперативно-yield'нутых fiber'ов. Вытесненный
     * (или вызвавший runtime.yield()) fiber кладётся СЮДА, не обратно в deque.
     * Причина: deque — LIFO для owner'а, re-push вытесненного CPU-fiber'а →
     * он сразу же re-popнут → peer'ы (включая ещё не стартовавшие, на дне
     * deque) голодают. Worker loop берёт из deque (свежие spawn'ы + разбуженные
     * fiber'ы — приоритет), и лишь когда deque пуст — из этой FIFO. Доступ
     * только из worker thread'а (fiber yield'ится НА нём, loop обрабатывает
     * ТАМ ЖЕ) → без mutex'а. Front-advancing массив с компактизацией. */
    mco_coro**        yielded;
    int               yielded_count;
    int               yielded_cap;
    int               yielded_head;
    /* Plan 83.7 (2026-05-25): runnext LIFO priority slot. Single-slot
     * priority queue для cache-warm handler chains (Go runtime
     * runnext + tokio LIFO slot parity).
     *
     * Same-worker wake (timer fire, channel send из owner-thread fiber)
     * stores fiber here вместо deque tail. Worker loop pops runnext
     * первым → woken fiber resumes immediately, instruction cache
     * + data cache warm от previous fiber.
     *
     * Option B (Tokio-style): NOT stealable — only owner thread reads
     * runnext. Max cache-warmth. Imbalanced workloads helped through
     * existing deque steal (Plan 44.5).
     *
     * Access: owner-thread-only (dispatch_ready owner-branch guarded
     * by _current_worker_id == w->id). Plain pointer — no atomic.
     * NULL = empty. */
    mco_coro*         runnext;
    /* Plan 83.6 (2026-05-24): per-worker SpawnCtx pool (Go P-mcache аналог).
     * 4 size classes (64/128/256/512 bytes — покрывают ~90% spawn-sites).
     * Larger contexts → Boehm fallback (rare).
     *
     * Lock-free: single owner (this worker thread). Other threads НЕ должны
     * push/pop. Cross-worker fiber move keeps base->_nova_pool_size — free
     * goes к worker'у который сейчас держит fiber'у (его TLS = this worker).
     *
     * INTRUSIVE list: free buffer первые sizeof(void*) bytes — next pointer
     * (overlaying NovaSpawnCtxBase._nova_parent_scope field). На acquire
     * pop, memset zeros весь buffer ДО возврата caller'у. Это критично —
     * избегает дополнительных GC_malloc_uncollectable calls per pool op
     * (которые defeats purpose pool'а).
     *
     * spawn_pool_free[cls] — head of intrusive singly-linked free list.
     * spawn_pool_count[cls] — current length (capped NOVA_SPAWN_POOL_MAX_PER_CLASS).
     *
     * Memory: max 256 entries × 4 classes × 512 bytes = 512KB per worker.
     * 16 workers × 512KB = 8MB total. Acceptable cap. */
    void*             spawn_pool_free[4];   /* intrusive: head ptr к freed buffer */
    int               spawn_pool_count[4];
    /* Plan 83.10.2 (2026-05-26): deferred uv_close queue for cross-thread
     * cancel dispatch. Timer handles are created on this worker's loop; cancel
     * may arrive from main or another worker. Close must happen on owner's
     * thread — we enqueue here + signal wake_handle → drain in _worker_async_cb. */
    NovaDeferredCloseQueue close_queue;
    /* [M-183-net2-loop-affinity-cross-thread-op] fix: deferred generic-call
     * queue for cross-thread uv-op issue (net.c read/write/accept/udp
     * send/recv when the issuing fiber was work-stolen off this handle's
     * owning worker since the handle was created). Same shape/drain path as
     * close_queue. */
    NovaDeferredCallQueue call_queue;
};

/* 4 size classes covering 64/128/256/512 byte contexts. Empirical: most
 * spawn-sites have ≤3 captures (≤ ~80 bytes). 256+ class catches closures
 * с many captures. > 512 falls back to direct Boehm path.
 *
 * Index: 0=64, 1=128, 2=256, 3=512. */
#define NOVA_SPAWN_POOL_SIZE_CLASSES 4
static const size_t _nova_spawn_pool_class_size[NOVA_SPAWN_POOL_SIZE_CLASSES] = {
    64, 128, 256, 512
};

/* Pool capacity per size class per worker. 256 × 4 × 16 workers × 512B max
 * = 8 MB total — bounded. Excess returns go к direct Boehm free (slow
 * path; rare under steady-state pool hit). */
#define NOVA_SPAWN_POOL_MAX_PER_CLASS 256

/* Pick size class index или -1 если size > 512. */
static int _nova_spawn_pool_class(size_t size) {
    for (int i = 0; i < NOVA_SPAWN_POOL_SIZE_CLASSES; i++) {
        if (size <= _nova_spawn_pool_class_size[i]) return i;
    }
    return -1;
}

/* Plan 44.7: timeslice до preemption. Go использует 10ms. */
#define NOVA_PREEMPT_SLICE_NS 10000000ULL

/* Plan 44.7: yielded-FIFO helpers. Single-threaded (worker owns it) — no
 * locking. push_back добавляет в хвост (с компактизацией/ростом), pop_front
 * снимает с головы. */
static void _worker_yielded_push(NovaWorker* w, mco_coro* co) {
    if (w->yielded_head + w->yielded_count >= w->yielded_cap) {
        if (w->yielded_head > 0) {
            /* Компактизация: сдвигаем живой хвост к началу. */
            for (int i = 0; i < w->yielded_count; i++) {
                w->yielded[i] = w->yielded[w->yielded_head + i];
            }
            w->yielded_head = 0;
        }
        if (w->yielded_count >= w->yielded_cap) {
            int new_cap = w->yielded_cap > 0 ? w->yielded_cap * 2 : 8;
            w->yielded = (mco_coro**)realloc(w->yielded,
                                             (size_t)new_cap * sizeof(mco_coro*));
            if (!w->yielded) abort();
            w->yielded_cap = new_cap;
        }
    }
    w->yielded[w->yielded_head + w->yielded_count] = co;
    w->yielded_count++;
}

static mco_coro* _worker_yielded_pop(NovaWorker* w) {
    if (w->yielded_count == 0) return NULL;
    mco_coro* co = w->yielded[w->yielded_head];
    w->yielded_head++;
    w->yielded_count--;
    if (w->yielded_count == 0) w->yielded_head = 0;
    return co;
}

/* Plan 83.6: pool acquire/release implementations defined later в этом
 * TU (после _workers + _current_worker_id TLS declarations). Public API
 * declared в runtime.h (nova_spawn_pool_acquire/release). */

/* ── Runtime state ─────────────────────────────────────────────── */

static NovaWorker*     _workers = NULL;
static int             _n_workers = 0;          /* materialized worker count */
static nova_atomic_int _round_robin = 0;

/* Rule V8 (stop is a state): the pool's state machine, one word. It is
 * written only with `_init_mu` held and read lock-free by every path that
 * is about to touch `_workers` or a handle inside it.
 *
 *   UNINIT --_materialize_pool--> RUNNING --nova_runtime_shutdown--> STOPPING
 *   STOPPING --workers joined, loops closed--> STOPPED
 *   STOPPED --explicit nova_runtime_init--> UNINIT (a new pool; the old one
 *              stays stopped for good)
 *
 * RUNNING   — spawns, wakes and deferred loop jobs are accepted.
 * STOPPING  — the worker array, its scopes and its handles are intact and
 *             every worker thread is alive until its join: a spawn or a
 *             wake is still accepted, the stop tail drains it and counts
 *             what never ran again.
 * STOPPED   — nothing is accepted. The fibers homed on the stopped pool
 *             keep their home: `_workers` is retired, not freed, because a
 *             parked fiber of a worker scope can still be woken after the
 *             stop (a main-thread fiber sending into its channel), and
 *             the wake reads `scope->dispatch_ready` of that home. Before
 *             this word the array was freed and that read was a use-after-
 *             free (SIGSEGV); now it is a refusal with a diagnostic.
 *
 * A spawn after the stop began is refused with a language-visible error
 * (`nv_panic`, the panic channel the runtime already reports through); a
 * wake or a deferred loop job has no return path to its caller
 * (`dispatch_ready` is void, the primitive's send already returned), so it
 * is refused with a diagnostic and a count. */
#define NOVA_POOL_UNINIT   0
#define NOVA_POOL_RUNNING  1
#define NOVA_POOL_STOPPING 2
#define NOVA_POOL_STOPPED  3
static nova_atomic_int _pool_state;
static nova_atomic_int _pool_refused_wakes;
static nova_atomic_int _pool_refused_loop_jobs;

/* Rule V8: pools that were stopped. They are never freed — "the fiber's home
 * lives until its last reader": a fiber parked on a worker scope outlives
 * the stop, and its wake reads the scope. The Boehm root registered on the
 * array in `_materialize_pool` stays for the same reason. Grows by one
 * array per pool stop; each is n_workers * sizeof(NovaWorker). */
typedef struct NovaRetiredPool {
    struct NovaRetiredPool* next;
    NovaWorker*             workers;
    int                     n_workers;
} NovaRetiredPool;
static NovaRetiredPool* _retired_pools = NULL;

/* Rule V7: the number of workers whose `searching` is 1. */
static nova_atomic_int _nsearching;

/* Bounded search before a worker may sleep (Rule V4: no waiting loop
 * without a bound). One pass = one service of the loop, one drain of every
 * queue and one steal scan over all peers; there is no yield or sleep in a
 * pass, so the bound is what keeps an idle pool from spinning. */
#define NOVA_WORKER_SEARCH_PASSES   4
/* Extra search rounds a worker grants itself while some OTHER worker is
 * still searching at the moment it would sleep (rule V7 (a)), after its
 * own passes are spent. Bounded: every worker's search ends by its own
 * pass budget, so these rounds end too. */
#define NOVA_WORKER_RECHECK_ROUNDS  2

/* Plan 83-go-cmn Ф.1: ONE global overflow run queue per runtime. Workers
 * spill HALF their ring here (nova_runq_put_slow) when it fills, and pull
 * from it (nova_globrunq_get_one) in the find-work loop. Initialized once in
 * the pool-materialize path. */
static NovaGlobalRunq  _nova_global_runq;

/* runq.h declares `extern NovaRunqDiag nova_runq_diag;` — defined once here
 * (runtime.c is the sole TU linked with the runtime; the standalone
 * test_runq.c compiles its OWN copy, never linked together → no ODR clash). */
NovaRunqDiag nova_runq_diag = {0};

/* runq.h declares `mco_coro** nova_co_schedlink(mco_coro*)` — defined once
 * here. Returns an lvalue-pointer to the intrusive overflow link on the
 * fiber's SpawnCtxBase (mco user-data). The schedlink field is mirrored in
 * the codegen SpawnCtx_N layouts (emit_c.rs) at the same offset. */
mco_coro** nova_co_schedlink(mco_coro* co) {
    NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);
    return base ? &base->schedlink : NULL;
}


/* Plan 83.11 Phase A diagnostics (Variant B): in-process runtime state dump.
 *
 * Lock-free, best-effort snapshot. Caller must accept inconsistency между
 * fields if other threads are mutating concurrently. Purpose — diagnostic
 * snapshot для post-hoc analysis, не correctness guarantee.
 *
 * Output format (one line per logical entity, prefix [tag]):
 *   === NOVA_RUNTIME_DUMP === reason=<str>
 *   [globals] n_workers=N driver_started=B armed=B materialized=B
 *   [diag-drv] <counters>
 *   [worker i] deque=N wake_pending=M runnext=<ptr>
 *     [w.i.scope] count=K
 *     [w.i.parked  s0..sK] 01010...
 *     [w.i.pwake   s0..sK] 00100...
 *     [w.i.fiber.slot=s] mco=<status> active_scope=<ptr>
 *   [driver] armed_list_size=N (per-scope)
 *   === END DUMP ===
 *
 * Thread-safety: no locks. Atomic loads where available. Pointer reads as
 * plain because we accept stale snapshot. Race-free against shutdown — caller
 * must ensure called BEFORE nova_runtime_shutdown. */
extern NovaDriver _nova_driver;  /* defined in driver.c */
/* Forward decls for state below — `_armed` / `_materialized` defined later in this file. */
static bool _armed;
static bool _materialized;
/* Plan 83.11 Phase A: track the currently-waiting supervised scope (set by
 * supervised_run_impl on main thread). dump can include its state. */
static struct NovaFiberQueue* _watchdog_active_scope = NULL;
void nova_runtime_set_watchdog_scope(struct NovaFiberQueue* q) {
    _watchdog_active_scope = q;
}
/* №656: two global counters over ONE population -- the fibers that
 * nova_runtime_spawn_into hands to a worker. spawn_dispatched grows when
 * such a fiber is pushed; first_run grows when such a fiber first passes
 * the resume gate (nova_resume_fiber, fibers.h). Both are unconditional
 * atomic increments; the two numbers are read by nova_diag656_read for the
 * state dump and by the runtime's own probe.
 *
 * What they do NOT say: the decrement of pending_remote is emitted by
 * codegen and is not counted; the counters are cumulative over the process,
 * not per scope; and the two reads are two loads, not one snapshot. */
static nova_atomic_int _g656_spawn_disp;
static nova_atomic_int _g656_first_run;
void nova_diag656_count_spawn(void)     { nova_aint_inc(&_g656_spawn_disp); }
void nova_diag656_count_first_run(void) { nova_aint_inc(&_g656_first_run); }

/* Two acquire loads, in two statements: first_run, then spawn_dispatched.
 * While workers run, either may change between the two or right after; the
 * pair is what the reader saw, not a consistent instant, and no relation
 * between the two numbers follows from the read itself. */
void nova_diag656_read(long long* first_run, long long* spawn_dispatched) {
    *first_run = (long long)nova_aint_load(&_g656_first_run);
    *spawn_dispatched = (long long)nova_aint_load(&_g656_spawn_disp);
}

/* [221.1 #862] Tentative declarations for the dump: the orphan scope is
 * defined far below (it lives next to the orphan spawn/drain code), and C
 * lets the same static object be declared tentatively more than once -- one
 * object results. Cheaper and more honest than hoisting the definition,
 * which would move it away from the code that owns it. */
static NovaFiberQueue _nova_orphan_scope;
static bool           _nova_orphan_scope_inited;
static int  _nova_exit_detached_leftover;   /* rule V5 + V8: see nova_runtime_drain_orphans */
static bool _nova_exit_detached_settled;
/* True only inside the atexit registration of the orphan scope
 * (nova_runtime_orphan_atexit): the process is ending through exit() while
 * a coroutine may run on this thread. Owner-thread plain bool. */
static bool _nova_orphan_atexit_exit;
static bool _nova_main_epilogue;            /* the drain of the root area ran: main is returning */

/* Registry 221.1 No.2155: WHERE a parked fiber stands. A parked coroutine
 * is on no OS thread, so `gdb`'s `thread apply all bt` never shows it. Its
 * stack is a plain memory block and its saved stack pointer is the second
 * word of the minicoro context on x86-64; the words from that pointer up to
 * the top of the block that read as code addresses INSIDE a function of this
 * program are, in order, the return addresses of its frames (innermost
 * first). Function pointers stored on the stack point AT a function's first
 * byte and are skipped. Called by nova_runtime_dump_state for every fiber. */
#if defined(__x86_64__) && defined(__ELF__)
#include <dlfcn.h>
#include <link.h>
/* The executable segments of the process (PT_LOAD with PF_X), collected once:
 * a word on a fiber's stack is a return address candidate only inside one of
 * them. */
#define NOVA_DBG_XSEG_MAX 512
static struct { uintptr_t lo, hi; } _nova_dbg_xseg[NOVA_DBG_XSEG_MAX];
static int _nova_dbg_xseg_n = -1;
static int _nova_dbg_xseg_cb(struct dl_phdr_info* info, size_t size, void* data) {
    (void)size; (void)data;
    for (int i = 0; i < info->dlpi_phnum; i++) {
        const ElfW(Phdr)* ph = &info->dlpi_phdr[i];
        if (ph->p_type != PT_LOAD || !(ph->p_flags & PF_X)) continue;
        if (_nova_dbg_xseg_n >= NOVA_DBG_XSEG_MAX) return 1;
        uintptr_t lo = (uintptr_t)info->dlpi_addr + ph->p_vaddr;
        _nova_dbg_xseg[_nova_dbg_xseg_n].lo = lo;
        _nova_dbg_xseg[_nova_dbg_xseg_n].hi = lo + ph->p_memsz;
        _nova_dbg_xseg_n++;
    }
    return 0;
}
static int _nova_dbg_in_text(uintptr_t a) {
    if (_nova_dbg_xseg_n < 0) {
        _nova_dbg_xseg_n = 0;
        dl_iterate_phdr(_nova_dbg_xseg_cb, NULL);
    }
    for (int i = 0; i < _nova_dbg_xseg_n; i++) {
        if (a >= _nova_dbg_xseg[i].lo && a < _nova_dbg_xseg[i].hi) return 1;
    }
    return 0;
}
static void _nova_dbg_frames_from(mco_coro* co, void* from_sp, const char* what);
void nova_dbg_dump_current_fiber(const char* why) {
    mco_coro* co = mco_running();
    if (!co) return;
    fprintf(stderr, "[fiber-dump] %s\n", why);
    _nova_dbg_frames_from(co, __builtin_frame_address(0), why);
}
static void _nova_dbg_fiber_frames(mco_coro* co) {
    if (!co || !co->context || !co->stack_base || co->stack_size == 0) return;
    _nova_dbg_frames_from(co, ((void**)co->context)[1], NULL);
}
static void _nova_dbg_frames_from(mco_coro* co, void* from_sp, const char* what) {
    void** rsp = (void**)from_sp;
    char* top = (char*)co->stack_base + co->stack_size;
    (void)what;
    if ((char*)rsp < (char*)co->stack_base || (char*)rsp >= top) {
        fprintf(stderr, "      frames: saved sp %p outside the stack block\n", (void*)rsp);
        return;
    }
    fprintf(stderr, "      frames (innermost first; @off = from nova_runtime_dump_state, nm names it):");
    int shown = 0;
    for (uintptr_t* p = (uintptr_t*)(((uintptr_t)rsp + sizeof(void*) - 1) & ~(uintptr_t)(sizeof(void*) - 1));
         (char*)p + sizeof(void*) <= top && shown < 40; p++) {
        if (!_nova_dbg_in_text(*p)) continue;
        Dl_info di;
        if (dladdr((void*)*p, &di) && di.dli_sname) {
            if (di.dli_saddr == (void*)*p) continue;  /* a function pointer, not a return address */
            fprintf(stderr, " %s+0x%lx", di.dli_sname, (unsigned long)(*p - (uintptr_t)di.dli_saddr));
        } else if (_nova_dbg_xseg_n > 0 && *p >= _nova_dbg_xseg[0].lo && *p < _nova_dbg_xseg[0].hi) {
            /* Inside the program itself. Its generated C makes every function
             * static, and such names live in the symbol table, not in the
             * dynamic one: dladdr knows none of them. Printed as an offset
             * from the anchor; `nm <program>` turns it back:
             *   addr = <offset> + <nova_runtime_dump_state in nm>. */
            fprintf(stderr, " @0x%lx", (unsigned long)((uintptr_t)*p - (uintptr_t)&nova_runtime_dump_state));
        } else {
            continue;
        }
        shown++;
    }
    fprintf(stderr, "%s\n", shown ? "" : " (none found)");
}
#else
/* Keep the diagnostic hook linkable where the ELF stack walker is unavailable. */
void nova_dbg_dump_current_fiber(const char* why) { (void)why; }
static void _nova_dbg_fiber_frames(mco_coro* co) { (void)co; }
#endif

void nova_runtime_dump_state(const char* reason) {
    fprintf(stderr, "=== NOVA_RUNTIME_DUMP === reason=%s\n",
            reason ? reason : "unspecified");
    /* Raw counters only; what they mean is the reader's call (№656). */
    long long first_run_656;
    long long spawn_dispatched_656;
    nova_diag656_read(&first_run_656, &spawn_dispatched_656);
    fprintf(stderr, "[656] spawn_dispatched=%lld first_run=%lld\n",
            spawn_dispatched_656, first_run_656);
    fprintf(stderr, "[globals] n_workers=%d driver_started=%d armed=%d materialized=%d\n",
            _n_workers,
            (int)nova_abool_load(&_nova_driver.started),
            (int)_armed, (int)_materialized);
    if (!_workers || _n_workers <= 0) {
        fprintf(stderr, "[workers] none materialized\n");
        fprintf(stderr, "=== END DUMP ===\n");
        return;
    }
    for (int wi = 0; wi < _n_workers; wi++) {
        NovaWorker* w = &_workers[wi];
        /* [221.1 #791] `yielded` IS PRINTED HERE BECAUSE THE DUMP WAS BLIND TO IT,
         * and that blindness is exactly what hid the defect. A fiber preempted by
         * sysmon (Plan 44.7) lands in this per-worker FIFO, not in runnext, not in
         * the ring, not in wake_pending -- so the dump showed it only as
         * "SUSPENDED but not parked" with no hint of WHERE it was waiting, and the
         * reader had no way to tell a lost wake from a lost re-schedule.
         *
         * The runtime already knows this queue can black-hole a fiber: the nested-
         * supervised pump drains it deliberately (Plan 83.4.5.12,
         * [M-187-supervised-nested-fiber-slot-race]) and its comment names this very
         * signature -- "the fiber SUSPENDED-not-parked with a non-empty
         * yielded-FIFO". A dump that cannot show the second half of that sentence
         * cannot confirm or refute it, which is why #791 stayed a guess for weeks.
         *
         * Diagnostic only: two more integers on a line that is already only printed
         * when something has gone wrong. */
        fprintf(stderr,
            "[worker %d] runnext=%p wake_pending=%d preempt_flag=%d stop=%d yielded=%d/%d ring=%u global=%d\n",
            wi, (void*)w->runnext, w->wake_pending_count,
            (int)__atomic_load_n(&w->preempt_flag, __ATOMIC_RELAXED),
            (int)nova_abool_load(&w->stop),
            w->yielded_count, w->yielded_cap,
            (unsigned)nova_runq_len(&w->runq),
            (int)_nova_global_runq.size);
        NovaFiberQueue* s = &w->scope;
        int count = (int)__atomic_load_n(&s->count, __ATOMIC_ACQUIRE);
        /* [221.1 #791] the scope POINTER, not just the counters: the
         * epilogue's slot release (nova_scope_free_slot) is addressed BY
         * scope, and the whole measurement turns on whether the scope it
         * freed is the scope that still holds the coroutine. Without the
         * address the two cannot be compared at all. */
        fprintf(stderr, "[w.%d.scope] q=%p count=%d cancel_req=%d pending_remote=%d\n",
            wi, (void*)s, count,
            (int)nova_abool_load(&s->cancel_requested),
            (int)nova_aint_load(&s->pending_remote));
        NovaSchedState* st = nova_sched_find_state(s);
        int cap = st ? nova_sched_cap_acq(st) : 0;
        if (cap > 0) {
            int show = cap < 128 ? cap : 128;
            fprintf(stderr, "[w.%d.parked  cap=%d] ", wi, cap);
            for (int i = 0; i < show; i++) {
                fputc(nova_sched_parked_load(st, i) ? '1' : '0', stderr);
            }
            fputc('\n', stderr);
            {
                /* Plan 83-go-cmn Ф.2: pending_wake deleted; dump park_state of
                 * each parked_co instead (0=NIL 1=WAIT 2=READY 3=DISPATCHED). */
                fprintf(stderr, "[w.%d.pstate  cap=%d] ", wi, cap);
                for (int i = 0; i < show; i++) {
                    mco_coro** _pco = nova_sched_parked_co_at(st, i);
                    mco_coro* _pc = _pco ? *_pco : NULL;
                    int v = _pc ? (int)nova_park_state_load(_pc) : 0;
                    fputc('0' + (v & 7), stderr);
                }
                fputc('\n', stderr);
            }
            /* Per-slot fiber detail. Show ALL slots с co!=NULL (any status), OR
             * с parked/pwake set. Skip purely empty slots (no fiber, no flags).
             * Plan 83.11 Phase A: critical для finding stuck-but-not-parked fibers. */
            int detail_max = count < cap ? count : cap;
            int alive_non_parked = 0;
            for (int i = 0; i < detail_max; i++) {
                bool pk = (bool)nova_sched_parked_load(st, i);
                /* Plan 83-go-cmn Ф.2: park_state of the parked_co replaces pwake. */
                mco_coro** _pco_p = nova_sched_parked_co_at(st, i);
                mco_coro* _pco = _pco_p ? *_pco_p : NULL;
                int ps = _pco ? (int)nova_park_state_load(_pco) : 0;
                mco_coro* co = (i < count) ? s->fibers[i] : NULL;
                if (!pk && !_pco && !co) continue;
                int mco_st = co ? (int)mco_status(co) : -1;
                NovaSpawnCtxBase* base = co ? (NovaSpawnCtxBase*)mco_get_user_data(co) : NULL;
                /* Detect "stuck": fiber alive (SUSPENDED) but not parked */
                bool stuck_alive = co && mco_st == MCO_SUSPENDED && !pk;
                if (stuck_alive) alive_non_parked++;
                fprintf(stderr,
                    /* [221.1 #791] `fstate` = _nova_fiber_state (IDLE/RUNNING/PARKED/DEAD).
                     * Its CAS is what decides WHO re-queues a woken fiber
                     * (wake = CAS PARKED->IDLE, and only the winner calls
                     * dispatch_ready), so without it the dump cannot tell a
                     * fiber nobody woke from one that was woken and then never
                     * queued -- and IDLE is documented as "suspended, NOT in any
                     * deque/wake-queue", which is exactly the state a lost
                     * re-schedule leaves behind. */
                    "[w.%d.fiber.s%d] co=%p mco_status=%d fstate=%d parent_scope=%p parked=%d pstate=%d hdl=%p stop_cb=%p%s\n",
                    wi, i, (void*)co, mco_st,
                    co ? (int)nova_fiber_state_load(co) : -1,
                    base ? (void*)base->_nova_parent_scope : NULL,
                    (int)pk, ps,
                    nova_sched_pending_handle_at(st, i) ? *nova_sched_pending_handle_at(st, i) : NULL,
                    (void*)(uintptr_t)(nova_sched_pending_stop_cb_at(st, i) ? (void*)*nova_sched_pending_stop_cb_at(st, i) : NULL),
                    stuck_alive ? " ⚠ STUCK_ALIVE_NOT_PARKED" : "");
                    _nova_dbg_fiber_frames(co);
            }
            if (alive_non_parked > 0) {
                fprintf(stderr,
                    "[w.%d] ⚠ %d alive-but-not-parked fibers (potential lost-wake or stuck-completion)\n",
                    wi, alive_non_parked);
            }
            /* Deque + runnext detail — fibers WAITING TO RUN but worker not draining */
            int dq_size = (int)nova_runq_len(&w->runq);
            if (dq_size > 0 || w->runnext) {
                fprintf(stderr, "[w.%d.deque] size=%d runnext=%p\n",
                        wi, dq_size, (void*)w->runnext);
            }
        } else {
            fprintf(stderr, "[w.%d.sched_state] NULL or empty\n", wi);
        }
    }
    /* Plan 83.11 Phase A: dump active supervised scope если установлен. */
    NovaFiberQueue* sup = (NovaFiberQueue*)_watchdog_active_scope;
    if (sup) {
        int sup_count = (int)__atomic_load_n(&sup->count, __ATOMIC_ACQUIRE);
        int sup_remote = (int)nova_aint_load(&sup->pending_remote);
        fprintf(stderr,
            "[supervised] scope=%p count=%d pending_remote=%d cancel_req=%d armed_sleeps_head=%p first_error=%s\n",
            (void*)sup, sup_count, sup_remote,
            (int)nova_abool_load(&sup->cancel_requested),
            (void*)sup->armed_sleeps_head,
            sup->first_error ? sup->first_error : "(null)");
        /* Show every slot — supervised's scope.fibers[] tracks completion */
        NovaSchedState* sst = nova_sched_find_state(sup);
        int sup_cap = sst ? nova_sched_cap_acq(sst) : 0;
        int sup_limit = sup_count < sup_cap ? sup_count : sup_cap;
        if (sup_limit > 256) sup_limit = 256;
        int alive_count = 0, dead_count = 0, null_count = 0;
        for (int i = 0; i < sup_count; i++) {
            mco_coro* co = sup->fibers ? sup->fibers[i] : NULL;
            if (!co) { null_count++; continue; }
            int mc = (int)mco_status(co);
            if (mc == MCO_DEAD) { dead_count++; continue; }
            alive_count++;
            NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);
            bool pk = (sst && i < sup_cap)
                ? (bool)nova_sched_parked_load(sst, i) : 0;
            /* Plan 83-go-cmn Ф.2: park_state replaces pwake. */
            int pw = (int)nova_park_state_load(co);
            fprintf(stderr,
                "[sup.fiber.s%d] co=%p mco=%d parent=%p parked=%d pstate=%d\n",
                i, (void*)co, mc,
                base ? (void*)base->_nova_parent_scope : NULL,
                (int)pk, pw);
        }
        fprintf(stderr,
            "[supervised.summary] slots=%d alive=%d dead=%d null=%d\n",
            sup_count, alive_count, dead_count, null_count);
        /* Walk armed_sleeps_head list if any */
        if (sup->armed_sleeps_head) {
            int n = 0;
            struct NovaSleepState* st = sup->armed_sleeps_head;
            while (st && n < 32) {
                fprintf(stderr,
                    "[supervised.armed.%d] st=%p scope=%p slot=%d\n",
                    n, (void*)st, (void*)st->scope, st->slot);
                st = st->next_in_scope;
                n++;
            }
        }
    }
    /* [221.1 #862] THE ORPHAN SCOPE, which this dump never printed. Every
     * worker scope above is listed, but the scope `nova_runtime_drain_orphans`
     * actually waits on is not one of them -- it is a file-static queue. So a
     * hang reported as `pre-exit-drain-...-remote-1` showed a counter with no
     * owner anywhere in the dump, and the investigation spent days reading
     * worker slots instead. Same class as the three blind spots closed for
     * #791 (yielded FIFO, fiber state, scope pointer): the dump did not lie,
     * it was silent exactly where the answer was.
     *
     * `count` never shrinks (slots are freed by nulling, see
     * nova_scope_free_slot), so a live entry is one whose `fibers[i]` is
     * non-NULL -- those are printed individually. */
    if (_nova_orphan_scope_inited) {
        NovaFiberQueue* osc = &_nova_orphan_scope;
        int ocount = (int)__atomic_load_n(&osc->count, __ATOMIC_ACQUIRE);
        fprintf(stderr,
                "[orphan] q=%p count=%d cancel_req=%d pending_remote=%d pending_sweeps=%d\n",
                (void*)osc, ocount,
                (int)nova_abool_load(&osc->cancel_requested),
                (int)nova_aint_load(&osc->pending_remote),
                (int)nova_aint_load(&osc->pending_sweeps));
        int olive = 0;
        for (int oi = 0; oi < ocount; oi++) {
            mco_coro* oco = osc->fibers[oi];
            if (!oco) continue;
            olive++;
            NovaSpawnCtxBase* obase = (NovaSpawnCtxBase*)mco_get_user_data(oco);
            fprintf(stderr,
                    "[orphan.fiber.s%d] co=%p mco_status=%d fstate=%d parent_scope=%p slot=%d\n",
                    oi, (void*)oco, (int)mco_status(oco),
                    (int)nova_fiber_state_load(oco),
                    obase ? (void*)obase->_nova_parent_scope : NULL,
                    obase ? obase->_nova_worker_slot : -999);
        }
        fprintf(stderr, "[orphan] live slots (fibers[i] != NULL): %d of %d\n",
                olive, ocount);
    } else {
        fprintf(stderr, "[orphan] scope never initialised (no detach in this program)\n");
    }
    fprintf(stderr, "=== END DUMP ===\n");
    fflush(stderr);
}

/* Plan 187 [M-187-watchdog-idle-server-kill]: see runtime.h doc-comment.
 * Deliberately independent of nova_runtime_dump_state's own per-worker loop
 * above (small, self-contained scan) rather than factored into a shared
 * helper — keeps the diagnostic dump's existing, already-battle-tested print
 * path untouched while this only answers "alarm or not". Same lock-free
 * stale-snapshot caveat as the full dump: a false "false" here (missed
 * stuck fiber) just delays the eventual real diagnosis by one more
 * threshold window (the caller re-arms and rechecks), it never permanently
 * suppresses it. */
bool nova_runtime_has_stuck_fibers(void) {
    if (!_workers || _n_workers <= 0) return false;
    for (int wi = 0; wi < _n_workers; wi++) {
        NovaWorker* w = &_workers[wi];
        NovaFiberQueue* s = &w->scope;
        int count = (int)__atomic_load_n(&s->count, __ATOMIC_ACQUIRE);
        NovaSchedState* st = nova_sched_find_state(s);
        int cap = st ? nova_sched_cap_acq(st) : 0;
        if (cap <= 0) continue;
        int detail_max = count < cap ? count : cap;
        for (int i = 0; i < detail_max; i++) {
            mco_coro* co = s->fibers ? s->fibers[i] : NULL;
            if (!co) continue;
            bool pk = (bool)nova_sched_parked_load(st, i);
            /* Same "stuck_alive" test as nova_runtime_dump_state's per-slot
             * detail loop: alive (SUSPENDED) but not cooperatively parked —
             * a legitimately-idle fiber (e.g. an accept-loop parked in
             * uv_accept) always has parked==true; lost-wake/orphaned slots
             * are SUSPENDED with parked==false. */
            if ((int)mco_status(co) == MCO_SUSPENDED && !pk) return true;
        }
    }
    return false;
}

/* Plan 83.1 Ф.4: lazy worker-пул. `_armed` — runtime.init() вызван
 * (M:N запрошен); `_materialized` — пул-потоки реально подняты (лениво,
 * на первом worker-bound spawn). `_target_workers` — резолвнутое число
 * worker'ов, зафиксированное на init/re-tune. До первого spawn пул не
 * существует: hello-world без spawn идёт на одном главном потоке,
 * 0 worker-потоков, 0 sysmon. */
static bool            _armed = false;
static bool            _materialized = false;
static int             _target_workers = 0;
static nova_mutex_t    _init_mu;
static bool            _init_mu_inited = false;
/* Plan 83.1 Ф.4: auto-shutdown — nova_runtime_shutdown регистрируется
 * через atexit() один раз при первом runtime.init. Покрывает graceful
 * cleanup на нормальном return из main и на exit(). */
static bool            _atexit_registered = false;

/* Plan 83.2 Ф.1 (2026-05-23): default-on M:N. До 83.2 пул armиtся
 * только явным `nova_runtime_init()`; без него spawn-пути падали на
 * single-thread cooperative-fallback. С 83.2 — auto-arm на старте
 * программы (через nova_runtime_auto_arm() из codegen-emit main())
 * + защитный auto-arm на каждом spawn-входе. Эквивалент
 * `nova_runtime_init(0)`: резолв maxprocs (NOVA_MAXPROCS env →
 * uv_available_parallelism), _armed=true, atexit-регистрация.
 *
 * [ИЗМЕНЕНО Plan 259 Слой 2, 2026-08-09, D451]: раньше здесь стояло
 * «Hello-world без spawn — _armed=true, но _materialized=false (пул не
 * поднят) → 0 worker-потоков» — верно ДО этого амендмента (D137/D138
 * lazy pool). Причина смены — №457: ленивая материализация «на первом
 * spawn» списывала цену старта пула (потоки + sysmon + per-worker
 * libuv loop) на того, кто СЛУЧАЙНО оказался первым, кто спавнит — что
 * могло быть внутри пользовательского `supervised(timeout:)`-бюджета
 * (тот же класс запрета, что №470/№474: не компенсировать дедлайн
 * длительностью инициализации). Теперь `nova_runtime_auto_arm()` сам
 * материализует пул сразу после arm (см. ниже) — ЛЮБАЯ armed-программа
 * (default-on M:N, без `NOVA_AUTOARM=0`) поднимает `maxprocs()`
 * worker-потоков на старте, даже hello-world без единого `spawn`.
 * Полностью ленивая материализация (0 threads без spawn) остаётся
 * достижимой ТОЛЬКО через `NOVA_AUTOARM=0` (без M:N вовсе). Подробности
 * и обоснование — D451 (spec/decisions/06-concurrency.md).
 * Идемпотентно, thread-safe через _init_mu. */
static bool _nova_autoarm_env_disabled(void);  /* fwd-decl, def ниже */
/* Plan 259 Слой 2 (D451): fwd-decl — nova_runtime_auto_arm() (ниже) теперь
 * материализует пул сразу после arm; полное определение _ensure_materialized
 * ближе к _materialize_pool (после nova_runtime_init), где ему самое место. */
static void _ensure_materialized(void);

static void _auto_arm_if_needed(void) {
    if (_armed) return;
    /* Plan 83.4.5.9 (2026-05-24): escape hatch — `NOVA_AUTOARM=0`
     * полностью отключает auto-arm даже на spawn-fallback. User-кодовая
     * `runtime.init(n)` явная не задействует _auto_arm_if_needed (она
     * сама себе arm'ит) — так что explicit user не блокируется этим
     * env-флагом. Convention: positive env-name (`AUTOARM`) с inverted
     * semantics; `=0`/`=false`/`=no` disables. Replaces legacy
     * `NOVA_NO_AUTOARM=1` (Plan 83.4.5.5; renamed Plan 83.4.5.9 для
     * избавления от двойного отрицания в env-name). */
    if (_nova_autoarm_env_disabled()) return;
    if (!_init_mu_inited) {
        nova_mutex_init(&_init_mu);
        _init_mu_inited = true;
    }
    nova_mutex_lock(&_init_mu);
    if (!_armed) {
        nova_hash_seed_ensure_init();
        _target_workers = nova_runtime_resolve_maxprocs(0);
        _armed = true;
        if (!_atexit_registered) {
            atexit(nova_runtime_shutdown);
            _atexit_registered = true;
        }
    }
    nova_mutex_unlock(&_init_mu);
}

/* Plan 83.4.5.9 Ф.1 (2026-05-24): escape hatch для cooperative-зависимых
 * тестов. Convention: positive env-name (`NOVA_AUTOARM`) с inverted
 * semantics — `=0`/`=false`/`=no` disables auto-arm. Replaces legacy
 * `NOVA_NO_AUTOARM=1` (Plan 83.4.5.5; renamed чтобы избавиться от
 * двойного отрицания в env-name; "не использовать инвертированных
 * имен в env" — project convention 2026-05-24).
 *
 * Когда `NOVA_AUTOARM=0` задан в env, `nova_runtime_auto_arm()`
 * становится no-op — runtime НЕ армится автоматически. spawn-codegen
 * под `is_initialized() == false` route fiber'ы в main scope queue
 * (cooperative drain), а не в worker deque (work-stealing). Это
 * восстанавливает bootstrap-семантику для тестов, специально проверяющих
 * round-robin ordering через `main_yield + Time.sleep(0)` патерн
 * (концептуально аналог Node `setImmediate` semantics).
 *
 * Tests с `// ENV NOVA_AUTOARM=0` будут работать одинаково на
 * armed-default builds и bootstrap. Production user-code остаётся armed
 * (default — unset либо `NOVA_AUTOARM=1`). Phenotype escape hatch —
 * same idea как `NOVA_MAXPROCS=1` directive для single-worker fallback,
 * но более radical (полный bootstrap mode).
 *
 * Cross-runtime parity: Go runtime НЕТ analog (нет cooperative-only mode);
 * tokio `current_thread` runtime — closest equivalent (single-thread async);
 * Node — всегда cooperative single-thread.
 *
 * Returns true если env заполнен AND равно "0"/"false"/"no" (либо
 * варианты "f"/"F"/"n"/"N" — case-insensitive первая буква).
 * Иначе (unset / "1" / "true" / garbage) returns false — auto-arm
 * enabled (default per D138). */
static bool _nova_autoarm_env_disabled(void) {
    const char* env = getenv("NOVA_AUTOARM");
    if (!env || env[0] == '\0') return false;  /* unset → enabled (default) */
    /* "0", "false", "no", "n", "f" (case-insensitive) → disable. */
    return (env[0] == '0' || env[0] == 'f' || env[0] == 'F'
            || env[0] == 'n' || env[0] == 'N');
}

/* The startup thread is known even with NOVA_AUTOARM=0. A negative
 * worker id also describes the driver and arbitrary libuv threads. */
#ifdef _MSC_VER
static __declspec(thread) bool _nova_is_main_thread = false;
#else
static __thread bool _nova_is_main_thread = false;
#endif

/* Public entry — Plan 83.2 Ф.1 codegen-emit'нутый вызов в main().
 * Plan 83.4.5.9: respect `NOVA_AUTOARM=0` escape hatch (positive
 * env-name; replaces legacy `NOVA_NO_AUTOARM=1`).
 *
 * Plan 259 Слой 2 (2026-08-09, №457, D451): материализует пул СРАЗУ
 * после arm — было отложено до первого worker-bound spawn (D137 lazy
 * pool), что рисковало списать цену старта (потоки + sysmon +
 * per-worker libuv loop + per-worker fiber-арена) на произвольный
 * spawn, включая spawn ВНУТРИ пользовательского
 * `supervised(timeout:)`-бюджета. Этот вызов — первая содержательная
 * строка эмитируемого `main()` (emit_c.rs::emit_main_wrapper, до тела
 * программы), поэтому вся цена материализации оплачивается ДО того,
 * как какой-либо пользовательский таймер мог начать отсчёт. Слой 1
 * этого же плана (fiber_arena.c: ленивые guard-страницы) — предпосылка:
 * без него материализация пула здесь была бы такой же дорогой, как
 * была, просто раньше по времени. `NOVA_AUTOARM=0` (`_nova_autoarm_
 * env_disabled` возвращает true и функция не арм'ит вовсе) остаётся
 * единственным способом получить 0 worker-потоков — материализация
 * достижима только через arm. */
void nova_runtime_auto_arm(void) {
    _nova_is_main_thread = true;
    if (_nova_autoarm_env_disabled()) return;
    _auto_arm_if_needed();
    _ensure_materialized();
}

/* Plan 44.5 Layer 5: main wake handle для cross-thread signal'а из
 * worker'а в main thread'а supervised_run wait-loop. Init'ится в
 * nova_runtime_init на nova_evloop (main thread's default loop). */
static uv_async_t      _main_wake;
static bool            _main_wake_inited = false;

/* Plan 83.10.2 (2026-05-26): deferred close queue for main thread's loop.
 * Init'd alongside _main_wake; drained in _main_wake_cb. */
static NovaDeferredCloseQueue _main_close_queue;
static bool                   _main_close_queue_inited = false;

/* [M-183-net2-loop-affinity-cross-thread-op] fix: deferred generic-call
 * queue for main thread's loop — mirrors _main_close_queue. */
static NovaDeferredCallQueue _main_call_queue;
static bool                  _main_call_queue_inited = false;

static void _main_wake_cb(uv_async_t* h) {
    (void)h;
    /* Plan 83.10.2: drain any deferred uv_close jobs scheduled for main loop. */
    if (_main_close_queue_inited) {
        nova_loop_drain_closes(&_main_close_queue);
    }
    /* [M-183-net2-loop-affinity-cross-thread-op] fix: drain any deferred
     * uv-op issue jobs scheduled for main loop. */
    if (_main_call_queue_inited) {
        nova_loop_drain_calls(&_main_call_queue);
    }
    /* No-op signal otherwise — wakes uv_run(UV_RUN_ONCE) in main thread.
     * Main thread checks scope.pending_remote after wake. */
}

/* ── Plan 44.7: sysmon (system monitor) thread ─────────────────────
 *
 * Аналог Go's sysmon goroutine. Отдельный OS-thread, не привязан к
 * worker'ам. Каждые ~10ms проходит по всем workers и если worker
 * крутит одну fiber'у дольше timeslice'а — выставляет preempt_flag.
 * Worker loop копирует флаг в TLS `_nova_should_yield`, который
 * проверяется codegen'ом в function prologue + loop backedge → fiber
 * кооперативно yield'ится. Это даёт честный CPU-sharing даже для
 * CPU-bound fibers без явного runtime.yield().
 *
 * Почему не signal-based (Go's SIGURG): minicoro mco_yield НЕ
 * async-signal-safe. TLS-флаг + codegen safepoints — 80% benefit за
 * 20% сложности (см. docs/plans/44.7-preemption.md, Вариант B). */
static uv_thread_t       _sysmon_thread;
static nova_atomic_bool  _sysmon_running;
static bool              _sysmon_started = false;

static void _sysmon_main(void* arg) {
    (void)arg;
    while (nova_abool_load(&_sysmon_running)) {
        uv_sleep(10);  /* ~10ms (Windows timer gran → ~15ms — приемлемо). */
        if (!nova_abool_load(&_sysmon_running)) break;
        uint64_t now = uv_hrtime();
        for (int i = 0; i < _n_workers; i++) {
            NovaWorker* w = &_workers[i];
            uint64_t started = __atomic_load_n(&w->current_fiber_start,
                                               __ATOMIC_RELAXED);
            /* started == 0 → worker idle / между fiber'ами — не trip. */
            if (started != 0 && (now - started) > NOVA_PREEMPT_SLICE_NS) {
                /* [M-211-preempt-flag-plain-race] relaxed atomic — see field
                 * comment above (NovaWorker.preempt_flag). */
                __atomic_store_n(&w->preempt_flag, 1, __ATOMIC_RELAXED);
            }
        }
    }
}

/* TLS: current worker id (для diagnostic). -1 = main thread. */
#ifdef _MSC_VER
static __declspec(thread) int _current_worker_id = -1;
#else
static __thread int _current_worker_id = -1;
#endif

/* One local root per owner. The root stays in its supervised_step queue even
 * across a yield: it never enters runnext, a worker ring or global overflow.
 * The registry guards only publication of the doorbell. A ticket contains
 * no dereferenceable reference to a coroutine, a loop or a suspended frame. */
/* D518. A GC-visible node owns each dynamic value until the owning
 * thread finishes. Register after successful construction so dependencies
 * are destroyed in reverse construction order, including nested init. */
typedef struct NovaThreadValue {
    struct NovaThreadValue *next;
    const void *key;
    void *value;
    NovaSlotFn cleanup;
    bool closing;
} NovaThreadValue;
#ifdef _MSC_VER
static __declspec(thread) NovaThreadValue *thread_values, *thread_initializing;
#else
static __thread NovaThreadValue *thread_values, *thread_initializing;
#endif

/* libuv owns the blocking workers. Their lifetime spans many offloads.
 * Install one destructor per physical thread, never one per work item. */
static uv_once_t pool_slot_once = UV_ONCE_INIT;
static nova_atomic_bool pool_slots_used;
#ifdef _WIN32
static DWORD pool_slot_key;
static VOID CALLBACK pool_slot_close(PVOID value) {
#else
static pthread_key_t pool_slot_key;
static void pool_slot_close(void *value) {
#endif
    if (!value) return;
    nova_thread_slots_close();
    nova_gc_unregister_my_thread();
}

static void pool_slot_init(void) {
#ifdef _WIN32
    pool_slot_key = FlsAlloc(pool_slot_close);
    if (pool_slot_key == FLS_OUT_OF_INDEXES) abort();
#else
    if (pthread_key_create(&pool_slot_key, pool_slot_close)) abort();
#endif
}

void nova_pool_slot_enter(void) {
    uv_once(&pool_slot_once, pool_slot_init);
#ifdef _WIN32
    if (FlsGetValue(pool_slot_key)) return;
    if (!FlsSetValue(pool_slot_key, &pool_slot_key)) abort();
#else
    if (pthread_getspecific(pool_slot_key)) return;
    if (pthread_setspecific(pool_slot_key, &pool_slot_key)) abort();
#endif
    (void)nova_gc_register_my_thread();
    nova_abool_store(&pool_slots_used, true);
}

void nova_pool_slots_shutdown(void) {
    if (!nova_abool_load(&pool_slots_used)) return;
    uv_library_shutdown();
#ifdef _WIN32
    FlsFree(pool_slot_key);
#else
    pthread_key_delete(pool_slot_key);
#endif
}

void nova_thread_slot_register(void *value, NovaSlotFn cleanup) {
    NovaThreadValue *node = nova_alloc_uncollectable(sizeof(*node));
    *node = (NovaThreadValue){thread_values, NULL, value, cleanup, false};
    thread_values = node;
}

void *nova_thread_slot(const void *key, size_t size, NovaSlotFn init, NovaSlotFn cleanup) {
    for (NovaThreadValue *p = thread_values; p; p = p->next) {
        if (p->key != key) continue;
        if (p->closing) NOVA_THROW("recursive thread slot cleanup");
        return p->value;
    }
    for (NovaThreadValue *p = thread_initializing; p; p = p->next)
        if (p->key == key) NOVA_THROW("recursive thread slot initialization");
    NovaThreadValue *node = nova_alloc_uncollectable(sizeof(*node));
    *node = (NovaThreadValue){thread_initializing, key, nova_alloc_uncollectable(size), cleanup, false};
    thread_initializing = node;
    NovaFailFrame failure;
    nova_fail_push(&failure);
    if (setjmp(failure.jmp)) {
        nova_fail_pop();
        thread_initializing = node->next;
        nova_free_uncollectable(node->value);
        nova_free_uncollectable(node);
        nova_rethrow_with_suppressed(&failure);
        abort();
    }
    init(node->value);
    nova_fail_pop();
    thread_initializing = node->next;
    node->next = thread_values;
    thread_values = node;
    return node->value;
}

void nova_thread_slots_close(void) {
    while (thread_values) {
        NovaThreadValue *node = thread_values;
        node->closing = true;
        if (node->cleanup) node->cleanup(node->value);
        NovaThreadValue **link = &thread_values;
        while (*link != node) link = &(*link)->next;
        *link = node->next;
        if (node->key) nova_free_uncollectable(node->value);
        nova_free_uncollectable(node);
    }
}

typedef struct NovaOwnerWait {
    struct NovaOwnerWait *next;
    uint64_t id;
} NovaOwnerWait;
typedef struct NovaPlacement NovaPlacement;
typedef struct NovaPin {
    struct NovaPin *next;
    mco_coro *co;
    bool ready;
    size_t resources;
    bool borrowed;
} NovaPin;
static bool _worker_wake_send(NovaWorker *w);
static int _nova_exit_grace_ms(void);
static void owner_drain(void);
typedef struct NovaOwnerSlot {
    struct NovaOwnerSlot *next;
    int generation;
    uint64_t wait;
    NovaOwnerWait *waits;
    bool main_thread, pumping;
    NovaWorker *worker;
    int reservations;
    NovaPlacement *inbox, *active;
    NovaPin *pins;
    uv_async_t *bell;
} NovaOwnerSlot;

static uv_once_t owner_once = UV_ONCE_INIT;
static uv_mutex_t owner_mu;
static NovaOwnerSlot *owners;
static int owner_serial;
#ifdef _MSC_VER
static __declspec(thread) NovaOwnerSlot local_owner;
#else
static __thread NovaOwnerSlot local_owner;
#endif

static void owner_mutex_init(void) {
    if (uv_mutex_init(&owner_mu)) abort();
}

static void owner_notified(uv_async_t *bell) { (void)bell; }
static void owner_closed(uv_handle_t *bell) { free(bell); }

void nova_owner_enter(NovaSpawnCtxBase *root, bool main_thread) {
    NovaOwnerSlot *slot = &local_owner;
    if (slot->generation || _current_worker_id >= 0 || mco_running()) abort();
    uv_loop_t *loop = nova_current_loop();
    if (main_thread != _nova_is_main_thread || main_thread != (loop == nova_evloop())) abort();
    uv_once(&owner_once, owner_mutex_init);
    if (!main_thread) {
        slot->bell = malloc(sizeof(*slot->bell));
        if (!slot->bell || uv_async_init(loop, slot->bell, owner_notified)) abort();
        uv_unref((uv_handle_t*)slot->bell);
    }
    uv_mutex_lock(&owner_mu);
    if (owner_serial == INT32_MAX) abort(); /* never recycle an identity */
    slot->generation = ++owner_serial;
    slot->wait = 0;
    slot->main_thread = main_thread;
    slot->next = owners;
    owners = slot;
    nova_owner_publish_generation(root, slot->generation);
    uv_mutex_unlock(&owner_mu);
}

void nova_owner_leave(void) {
    NovaOwnerSlot *slot = &local_owner;
    if (!slot->generation || mco_running()) abort();
    uv_mutex_lock(&owner_mu);
    if (slot->waits || slot->reservations || slot->pins) abort();
    NovaOwnerSlot **link = &owners;
    while (*link != slot) link = &(*link)->next;
    *link = slot->next;
    slot->generation = 0;
    uv_mutex_unlock(&owner_mu);
    /* All sends completed before unlink. The close callback owns storage. */
    if (slot->bell) uv_close((uv_handle_t*)slot->bell, owner_closed);
    slot->bell = NULL;
}

int nova_owner_join_target(void) {
    /* The main pump already has the generated child epilogue signal. */
    return local_owner.bell ? local_owner.generation : 0;
}

/* A callback registration site does not prove the thread of invocation.
 * Foreign code can reject an unknown/stale entry before touching a handle. */
bool nova_owner_is_current(int generation) {
    return generation > 0 && generation == local_owner.generation;
}

void nova_owner_assert_current(int generation) {
    if (!nova_owner_is_current(generation)) abort();
}

NovaOwnerTicket nova_owner_arm(int generation) {
    if (!generation) return (NovaOwnerTicket){0};
    nova_owner_assert_current(generation);
    NovaOwnerSlot *slot = &local_owner;
    uv_mutex_lock(&owner_mu);
    if (slot->wait == UINT64_MAX) abort();
    NovaOwnerWait *wait = malloc(sizeof(*wait));
    if (!wait) abort();
    *wait = (NovaOwnerWait){slot->waits, slot->wait + 1};
    slot->waits = wait;
    NovaOwnerTicket ticket = {(uintptr_t)slot, generation, ++slot->wait};
    uv_mutex_unlock(&owner_mu);
    return ticket;
}

void nova_owner_disarm(NovaOwnerTicket ticket) {
    if (!ticket.generation) return;
    nova_owner_assert_current(ticket.generation);
    uv_mutex_lock(&owner_mu);
    NovaOwnerWait **link = &local_owner.waits;
    while (*link && (*link)->id != ticket.wait) link = &(*link)->next;
    if (!*link || ticket.slot != (uintptr_t)&local_owner) abort();
    NovaOwnerWait *wait = *link;
    *link = wait->next;
    free(wait);
    uv_mutex_unlock(&owner_mu);
}

/* Publication can let a cancelled sleeper disarm and start another wait
 * before the publisher reaches the park word. Validate under the same lock
 * as disarm, before touching that word. A stale publisher must not claim
 * DESC -> IDLE and then discard the only notification for the new wait. */
static bool owner_wake(NovaOwnerTicket ticket, mco_coro *co, NovaSpawnCtxBase *base) {
    if (!ticket.generation) return false;
    bool found = false;
    uv_mutex_lock(&owner_mu);
    for (NovaOwnerSlot *slot = owners; slot; slot = slot->next) {
        if (slot->generation != ticket.generation) continue;
        if (ticket.wait) {
            NovaOwnerWait *wait = slot->waits;
            while (wait && ticket.wait != wait->id) wait = wait->next;
            if (ticket.slot != (uintptr_t)slot || !wait) break;
        }
        if (base && !nova_published_elect(co, base)) break;
        // The wake election has been won. A dynamically pinned worker
        // fiber has no private queue to poll. Publish to its owner only.
        if (co && slot->worker) {
            for (NovaPin *pin = slot->pins; pin; pin = pin->next) {
                if (pin->co == co) {
                    pin->ready = true;
                    break;
                }
            }
        }
        if (slot->bell) {
            if (nova_wake_signal(slot->bell)) abort();
        } else if (slot->worker) _worker_wake_send(slot->worker);
        else nova_runtime_poke_bootstrap_driver();
        found = true;
        break;
    }
    uv_mutex_unlock(&owner_mu);
    return found;
}

void nova_owner_ready(int generation, mco_coro *co) {
    owner_wake((NovaOwnerTicket){0, generation, 0}, co, NULL);
}

bool nova_owner_notify(NovaOwnerTicket ticket) {
    return owner_wake(ticket, NULL, NULL);
}

void nova_owner_wake_published(NovaOwnerTicket ticket, mco_coro *co, NovaSpawnCtxBase *base) {
    (void)owner_wake(ticket, co, base);
}

/* D441. A dedicated call has a private root, cancellation scope and loop.
 * Its caller stays parked until cleanup has finished, including when a
 * cancel wins the race against thread creation or wake publication. */
typedef struct {
    NovaSpawnCtxBase root;
    void (*body)(void *);
    void *args;
    NovaEffectSnapshot effects;
    NovaFailFrame failure;
    NovaThrowSite site;
    NovaThrowTrace trace;
    NovaCancelToken *token;
    NovaOwnerTicket ticket;
    mco_coro *caller;
    nova_atomic_bool done;
    bool failed;
} NovaDedicatedCall;

static void dedicated_entry(mco_coro *co) {
    NovaDedicatedCall *call = mco_get_user_data(co);
    nova_fail_push(&call->failure);
    call->failure.dispatch_boundary = 1;
    if (!setjmp(call->failure.jmp)) {
        call->body(call->args);
    } else {
        call->site = _nova_throw_site;
        call->trace = _nova_throw_trace;
        call->failed = true;
    }
    nova_fail_pop();
}

static void dedicated_publish(void *arg) {
    NovaDedicatedCall *call = arg;
    nova_abool_store(&call->done, true);
}

static nova_bool dedicated_done(void *arg) {
    NovaDedicatedCall *call = arg;
    return nova_abool_load(&call->done);
}

static NovaStopMode dedicated_stop(void *arg) {
    nova_cancel_token_cancel((NovaCancelToken *)arg);
    return NOVA_STOP_ASYNC;
}

/* Reserve before publishing the proxy, including detached tasks whose
 * creator can return before a worker picks up the proxy. */
int nova_owner_reserve(bool main_thread) {
    uv_once(&owner_once, owner_mutex_init);
    uv_mutex_lock(&owner_mu);
    NovaOwnerSlot *slot = &local_owner;
    if (main_thread) {
        slot = owners;
        while (slot && !slot->main_thread) slot = slot->next;
        if (!slot) abort();
    } else if (!slot->generation) {
        if (_current_worker_id < 0 || owner_serial == INT32_MAX) abort();
        slot->generation = ++owner_serial;
        slot->worker = &_workers[_current_worker_id];
        slot->next = owners;
        owners = slot;
    }
    if (slot->reservations == INT32_MAX) abort();
    ++slot->reservations;
    int id = slot->generation;
    uv_mutex_unlock(&owner_mu);
    return id;
}

// Executed on the current fiber before evaluating a bound constructor.
// A main, dedicated or explicitly placed fiber already has an owner.
static NovaPin *owner_find_pin(mco_coro *co) {
    // Membership changes only on this worker. Other threads can set
    // ready under owner_mu, but cannot link or unlink a pin.
    for (NovaPin *p = local_owner.pins; p; p = p->next)
        if (p->co == co) return p;
    return NULL;
}

void nova_pin_current(bool constructing) {
    if (_current_worker_id < 0) return;
    mco_coro *co = mco_running();
    // Thread storage is also destroyed from the native worker epilogue.
    // That stack cannot migrate and has no coroutine to pin.
    if (!co) return;
    NovaSpawnCtxBase *base = mco_get_user_data(co);
    if (nova_owner_generation(base)) {
        if (constructing) {
            NovaPin *pin = owner_find_pin(co);
            if (pin) {
                if (pin->resources == SIZE_MAX) abort();
                ++pin->resources;
            }
        }
        return;
    }
    int id = nova_owner_reserve(false);
    NovaPin *pin = malloc(sizeof(*pin));
    if (!pin) abort();
    uv_mutex_lock(&owner_mu);
    *pin = (NovaPin){local_owner.pins, co, false, constructing ? 1u : 0u, !constructing};
    local_owner.pins = pin;
    nova_owner_publish_generation(base, id);
    uv_mutex_unlock(&owner_mu);
}

NovaFailFrame *nova_pin_begin(void) {
    nova_pin_current(true);
    if (_current_worker_id < 0 || !_nova_fail_top || !owner_find_pin(mco_running()))
        return NULL;
    _nova_fail_top->rollback_pin = nova_pin_cleaned;
    ++_nova_fail_top->pending_pins;
    return _nova_fail_top;
}

static void owner_release_pin(mco_coro *co, NovaSpawnCtxBase *base) {
    if (!nova_owner_generation(base)) return;
    nova_owner_assert_current(nova_owner_generation(base));
    uv_mutex_lock(&owner_mu);
    NovaPin **link = &local_owner.pins;
    while (*link && (*link)->co != co) link = &(*link)->next;
    if (*link) {
        NovaPin *pin = *link;
        *link = pin->next;
        --local_owner.reservations;
        nova_owner_publish_generation(base, 0);
        free(pin);
    }
    uv_mutex_unlock(&owner_mu);
}

// Called after cleanup has returned or thrown, on the same worker.
// Explicit task placement has no dynamic pin and outlives every binding.
void nova_pin_cleaned(void) {
    if (_current_worker_id < 0) return;
    mco_coro *co = mco_running();
    NovaPin *pin = owner_find_pin(co);
    if (!pin || !pin->resources) return;
    if (!--pin->resources && !pin->borrowed)
        owner_release_pin(co, mco_get_user_data(co));
}

struct NovaPlacement {
    NovaPlacement *next;
    NovaDedicatedCall *call;
    bool awaiting_driver;
    NovaFiberQueue q;
};

static void owner_submit(int target, NovaDedicatedCall *call) {
    NovaPlacement *req = nova_alloc_uncollectable(sizeof(*req));
    req->call = call;
    req->awaiting_driver = false;
    uv_mutex_lock(&owner_mu);
    NovaOwnerSlot *slot = owners;
    while (slot && slot->generation != target) slot = slot->next;
    if (!slot || !slot->reservations) abort();
    req->next = slot->inbox;
    slot->inbox = req;
    uv_mutex_unlock(&owner_mu);
    nova_owner_notify((NovaOwnerTicket){0, target, 0});
}

/* Only the physical owner touches active queues. Never hold owner_mu
 * across user code or a cancellation callback. */
bool nova_owner_in_step(void) {
    return local_owner.pumping && mco_running() != NULL;
}

void nova_owner_pump(void) {
    NovaOwnerSlot *slot = &local_owner;
    if (!slot->generation || slot->pumping || nova_fiber_has_resumer()) return;
    slot->pumping = true;
    uv_mutex_lock(&owner_mu);
    // The yielded FIFO is private to this worker and cannot be stolen.
    for (NovaPin *pin = slot->pins; pin; pin = pin->next) {
        if (pin->ready) {
            pin->ready = false;
            _worker_yielded_push(slot->worker, pin->co);
        }
    }
    NovaPlacement *batch = slot->inbox;
    slot->inbox = NULL;
    uv_mutex_unlock(&owner_mu);
    while (batch) {
        NovaPlacement *req = batch;
        batch = req->next;
        req->next = slot->active;
        slot->active = req;
        NovaDedicatedCall *call = req->call;
        nova_scope_init(&req->q);
        nova_owner_publish_generation(&call->root, slot->generation);
        nova_cancel_token_bind(call->token, &req->q);
        nova_fiber_spawn_into(&req->q, dedicated_entry, call);
        *req->q.fiber_effect_snapshot[0] = call->effects;
    }
    NovaPlacement **link = &slot->active;
    while (*link) {
        NovaPlacement *req = *link;
        NovaFiberQueue *q = &req->q;
        int alive = nova_supervised_step(q);
        if (alive > nova_sched_count_parked(q)) {
            // Cooperative yield, including a nested join. No outside event
            // will wake a runnable child when the driver goes back to sleep.
            if (slot->worker) _worker_wake_send(slot->worker);
            else if (slot->bell) nova_wake_signal(slot->bell);
            else nova_runtime_signal_main();
        }
        if (alive || nova_aint_load(&q->pending_remote) || nova_aint_load(&q->pending_sweeps)) {
            link = &req->next;
            continue;
        }
        NovaDedicatedCall *call = req->call;
        if (!req->awaiting_driver) {
            nova_cancel_token_unbind(call->token);
            req->awaiting_driver = true;
        }
        if (!nova_driver_ack_or_notify(q, slot->generation)) {
            link = &req->next;
            continue;
        }
        nova_sched_drop_state(q);
        nova_scope_release_pre_cancel(q);
        if (q->ctx_pins) nova_free_uncollectable(q->ctx_pins);
        *link = req->next;
        uv_mutex_lock(&owner_mu);
        --slot->reservations;
        uv_mutex_unlock(&owner_mu);
        nova_goready_publish_to(call->ticket, call->caller, dedicated_publish, call);
        nova_free_uncollectable(req);
    }
    slot->pumping = false;
}

static void owner_drain(void) {
    uint64_t start = uv_hrtime();
    int grace = _nova_exit_grace_ms();
    for (;;) {
        uv_mutex_lock(&owner_mu);
        int left = local_owner.reservations;
        uv_mutex_unlock(&owner_mu);
        if (!left) return;
        nova_owner_pump();
        if (grace >= 0 && (uv_hrtime() - start) / 1000000 >= (uint64_t)grace)
            for (NovaPlacement *r = local_owner.active; r; r = r->next)
                nova_cancel_token_cancel(r->call->token);
        uv_run(nova_current_loop(), UV_RUN_NOWAIT);
        uv_sleep(1);
    }
}

static void dedicated_run(void *arg) {
    NovaDedicatedCall *call = arg;
    nova_gc_register_my_thread();
#if NOVA_FIBER_ARENA_ENABLED
    nova_fiber_arena_register_native_stack();
    nova_fiber_arena_init();
#endif
    uv_loop_t loop;
    if (uv_loop_init(&loop)) abort();
    _nova_current_loop = &loop;
    nova_register_effect_storage(nova_forbid_top_slot());
    nova_register_effect_storage((void**)&_nova_handler_Fail);
    void (*reg)(void) = __atomic_load_n(&_nova_register_effects_fn, __ATOMIC_ACQUIRE);
    if (reg) reg();
    nova_effect_snapshot_restore(&call->effects);

    NovaFiberQueue q;
    nova_scope_init(&q);
    nova_owner_enter(&call->root, false);
    nova_cancel_token_bind(call->token, &q);
    nova_fiber_spawn_into(&q, dedicated_entry, call);
    nova_supervised_run_cancel(&q, call->token);
    owner_drain();
    nova_thread_slots_close();
    nova_owner_leave();
    uv_run(&loop, UV_RUN_DEFAULT);
    if (uv_loop_close(&loop)) abort();
    _nova_current_loop = NULL;
    nova_effect_roots_retract();
#if NOVA_FIBER_ARENA_ENABLED
    nova_fiber_arena_unregister_native_stack();
    nova_fiber_arena_thread_exit();
#endif
    nova_goready_publish_to(call->ticket, call->caller, dedicated_publish, call);
    nova_gc_unregister_my_thread();
}

typedef struct {
    uv_thread_t thread;
    bool joined;
} NovaDedicatedJoin;

static void dedicated_join(void *arg) {
    NovaDedicatedJoin *join = arg;
    if (nova_runtime_current_worker_id() >= 0) abort();
    join->joined = uv_thread_join(&join->thread) == 0;
}

void nova_os_thread_call(void (*body)(void *), void *args) {
    nova_placed_call(0, body, args);
}
void nova_placed_call(int target, void (*body)(void *), void *args) {
    NovaFiberQueue *scope = _nova_active_scope;
    int slot = _nova_active_slot;
    mco_coro *caller = mco_running();
    NovaDedicatedCall *call = nova_alloc(sizeof(*call));
    call->root._nova_worker_slot = call->root._nova_parent_slot = -1;
    call->caller = caller;
    call->body = body;
    call->args = args;
    call->token = nova_cancel_token_new();
    nova_abool_init(&call->done, false);
    nova_effect_snapshot_save(&call->effects);
    int mark = 0;
    if (caller) {
        mark = nova_sched_wait_mark(scope, slot);
        call->ticket = nova_owner_arm(nova_owner_generation(_nova_fiber_base(caller)));
        nova_sched_register_pending(scope, slot, call->token, dedicated_stop);
    }
    NovaDedicatedJoin join = {0};
    int rc = 0;
    if (target) {
        if (!caller) abort();
        owner_submit(target, call);
    } else rc = uv_thread_create(&join.thread, dedicated_run, call);
    if (caller) {
        if (!rc) nova_sched_park_until(scope, slot, dedicated_done, call);
        nova_sched_unregister_pending(scope, slot);
        nova_owner_disarm(call->ticket);
    }
    if (rc) NOVA_THROW("cannot create dedicated OS thread");
    /* Submit only after the child has drained its loop. Joining a live
     * body in the pool could starve nested offloads. A queued join must
     * survive cancellation, unlike an ordinary blocking operation. */
    if (target) join.joined = true;
    else if (caller && nova_runtime_current_worker_id() >= 0) {
        nova_blocking_offload_impl(_nova_active_scope, _nova_active_slot,
                                    dedicated_join, &join, false);
    } else {
        dedicated_join(&join);
    }
    if (!join.joined) abort();
    if (caller) {
        NovaFiberQueue *cancelled = nova_sched_fiber_cancelled_scope();
        if (cancelled) nova_sched_wait_cancelled(cancelled);
        nova_sched_wait_interrupt_note(scope, slot, mark);
    }
    if (call->failed) {
        NovaFailFrame *f = &call->failure;
        if (f->error_kind == NOVA_THROW_CANCEL) {
            nova_throw_cancel_reason(f->error_msg, f->error_reason_ptr);
        } else {
            nova_rethrow_scope_message(f->error_msg, f->error_kind, f->error_user_payload,
                                       f->error_user_type_id, f->error_suppressed,
                                       &call->site, &call->trace);
        }
    }
}

/* ── Plan 83.6: per-worker SpawnCtx pool implementation ─────────── */

/* Acquire SpawnCtx из P-local pool либо Boehm fallback.
 *
 * Returns zero-initialized buffer of size `_nova_spawn_pool_class_size[cls]`
 * для slot size class (>= requested size), либо exactly `size` если
 * out of bounds (size > 512 → direct Boehm uncollectable).
 *
 * Fast path: lock-free pop из per-worker free list (single owner = this thread).
 * Slow path: GC_malloc_uncollectable (rare — pool empty under contention или
 * first spawn в worker lifecycle).
 *
 * Caller (codegen) НЕ требует доступа к size class: returned buffer
 * automatically has `base->_nova_pool_size` set к class size (либо 0 если
 * oversize fallback path). Release later использует это поле. */
void* nova_spawn_pool_acquire(size_t size) {
    int cls = _nova_spawn_pool_class(size);
    if (cls < 0) {
        /* Oversize — direct Boehm. _nova_pool_size = 0 marker (no pool route). */
        void* p = nova_alloc_uncollectable(size);
        if (p) {
            NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)p;
            base->_nova_pool_size = 0;  /* mark "not from pool" */
            base->_nova_select_pool = NULL;  /* Plan 244 Ф.2: never rely on zero-fill */
        }
        return p;
    }

    int wid = _current_worker_id;
    if (wid < 0) {
        /* Main thread или unregistered context — fallback Boehm.
         * Important: main thread под bootstrap calls spawn_into → codegen
         * routes через regular nova_alloc, не сюда. _armed M:N path:
         * caller всегда worker thread → wid >= 0. */
        void* p = nova_alloc_uncollectable(_nova_spawn_pool_class_size[cls]);
        if (p) {
            NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)p;
            base->_nova_pool_size = _nova_spawn_pool_class_size[cls];
            base->_nova_select_pool = NULL;
        }
        return p;
    }

    NovaWorker* w = &_workers[wid];
    void* head = w->spawn_pool_free[cls];
    if (head) {
        /* Fast path: pop intrusive head. Lock-free — single owner.
         * Free buffer holds next pointer в первых sizeof(void*) bytes. */
        void* next = *(void**)head;
        w->spawn_pool_free[cls] = next;
        w->spawn_pool_count[cls]--;
        /* Zero-init reused buffer. memset is cheap (~30ns for 256B на modern CPU). */
        memset(head, 0, _nova_spawn_pool_class_size[cls]);
        NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)head;
        base->_nova_pool_size = _nova_spawn_pool_class_size[cls];
        return head;
    }

    /* Slow path: Boehm uncollectable. */
    void* p = nova_alloc_uncollectable(_nova_spawn_pool_class_size[cls]);
    if (p) {
        NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)p;
        base->_nova_pool_size = _nova_spawn_pool_class_size[cls];
        base->_nova_select_pool = NULL;
    }
    return p;
}

/* Release SpawnCtx back to P-local pool либо Boehm free.
 *
 * Fast path: pool not full → push back. Lock-free single owner.
 * Slow path: pool capped OR oversize OR no worker thread → Boehm free.
 *
 * Caller passes `size` = `base->_nova_pool_size` (0 if "not from pool"
 * → direct Boehm free). */
void nova_spawn_pool_release(void* ctx, size_t size) {
    if (!ctx) return;
    if (size == 0) {
        /* Allocation went через oversize/legacy path — direct Boehm free. */
        nova_free_uncollectable(ctx);
        return;
    }
    int cls = _nova_spawn_pool_class(size);
    if (cls < 0) {
        nova_free_uncollectable(ctx);
        return;
    }

    int wid = _current_worker_id;
    if (wid < 0) {
        /* Main thread free path — pool not available. Direct Boehm. */
        nova_free_uncollectable(ctx);
        return;
    }

    NovaWorker* w = &_workers[wid];
    if (w->spawn_pool_count[cls] >= NOVA_SPAWN_POOL_MAX_PER_CLASS) {
        /* Pool capped — excess Boehm free. */
        nova_free_uncollectable(ctx);
        return;
    }


    /* Intrusive push: store next pointer в первых bytes ctx'а.
     * No Boehm alloc — single-instruction overhead. */
    *(void**)ctx = w->spawn_pool_free[cls];
    w->spawn_pool_free[cls] = ctx;
    w->spawn_pool_count[cls]++;
}

/* Plan 83.6: drain pool entries на worker shutdown. Called from
 * nova_runtime_shutdown после worker join. Frees all retained ctx
 * buffers через Boehm (no separate entry structs — intrusive list). */
static void _nova_spawn_pool_drain(NovaWorker* w) {
    for (int cls = 0; cls < NOVA_SPAWN_POOL_SIZE_CLASSES; cls++) {
        void* head = w->spawn_pool_free[cls];
        while (head) {
            void* next = *(void**)head;
            nova_free_uncollectable(head);
            head = next;
        }
        w->spawn_pool_free[cls] = NULL;
        w->spawn_pool_count[cls] = 0;
    }
}

/* ── Worker main ──────────────────────────────────────────────── */

/* uv_async callback — fires when cross-worker spawn pushes fiber, or
 * when a deferred uv_close is enqueued for this worker's loop (Plan 83.10.2). */
static void _worker_async_cb(uv_async_t* h) {
    NovaWorker* w = (NovaWorker*)h->data;
    if (w) {
        /* Plan 83.10.2: drain cross-thread uv_close jobs on this loop's thread. */
        nova_loop_drain_closes(&w->close_queue);
        /* [M-183-net2-loop-affinity-cross-thread-op] fix: drain cross-thread
         * uv-op issue jobs (net.c read/write/accept/udp send/recv marshaled
         * here after a work-steal moved the issuing fiber off this worker). */
        nova_loop_drain_calls(&w->call_queue);
    }
    /* Wake-up itself signals uv_run; actual fiber drain in worker loop. */
}

/* Plan 44.5 Layer 5 park/wake: dispatch hook called by nova_sched_wake.
 * Same-thread (owner wake via timer on own loop): direct deque push.
 * Cross-thread (wake from different worker or main thread): mutex-protected
 * wake_pending list + uv_async_send to wake the target worker's uv_run. */
/* 221.1 nested-scope-channel-hang: workers currently waiting inside a nested
 * scope pump (nova_runtime_worker_pump_scope step 5). Zero → the caller does
 * not walk the worker table at all. */
static nova_atomic_int _pump_waiters;

/* Rule V7: every signal to a worker's wake_handle and to the main thread's
 * _main_wake goes through nova_wake_signal (eventloop.h) -- the ones that
 * stood in _worker_dispatch_ready, the deferred close/call queues,
 * nova_runtime_shutdown, nova_runtime_spawn_global and
 * nova_runtime_signal_main. */

/* Test door of the sleep rule (Rule V7), armed by NOVA_TEST_SLEEP_DOOR=1.
 *
 * It plays the losing side of the one interleaving a wake token exists for:
 * the signal reaches the worker AFTER its last drain of the pass and is
 * consumed BEFORE the sleep decision — the shape of the lost stop wake
 * (№694), here for a fiber. Armed, it stops worker 0 once, at its first
 * sleep decision after the search: the worker stays in that window until
 * a cross-thread wake was published to it (bounded — 5 s, then the door
 * gives up and reports nothing), then services its loop once (that
 * consumes the signal) and continues to the sleep decision. Without the
 * token the worker blocks there for good: the signal is spent and nothing
 * is left to re-search on. One shot; inert unless the env knob is set. */
#define NOVA_SLEEP_DOOR_WAIT_NS 5000000000ULL
static nova_atomic_int _sleep_door_armed;
static nova_atomic_int _sleep_door_claimed;
static nova_atomic_int _sleep_door_held;
static nova_atomic_int _sleep_door_published;
static void _sleep_door_env_init(void) {
    const char* e = getenv("NOVA_TEST_SLEEP_DOOR");
    if (e && e[0] == '1') nova_aint_store(&_sleep_door_armed, 1);
}
/* Called by the cross-thread publisher of worker 0 AFTER its signal, while
 * the door holds it: the publish the fixture wants to land in the window.
 * After the signal on purpose — the door consumes that signal, so it must
 * not learn of the publish before the signal exists. */
static void _sleep_door_note_publish(NovaWorker* w) {
    if (__atomic_load_n(&_sleep_door_held, __ATOMIC_ACQUIRE) && w->id == 0)
        __atomic_add_fetch(&_sleep_door_published, 1, __ATOMIC_RELEASE);
}
/* The window itself, at the worker's sleep decision. Returns true when the
 * door played (the signal of a publish is now consumed); false when the
 * door is not armed, already used, or not for this worker. */
static bool _sleep_door_play(NovaWorker* w) {
    if (w->id != 0) return false;
    if (!nova_aint_load(&_sleep_door_armed)) return false;
    if (!nova_aint_cas(&_sleep_door_claimed, &(int32_t){0}, 1)) return false;
    nova_aint_store(&_sleep_door_held, 1);
    uint64_t deadline = uv_hrtime() + NOVA_SLEEP_DOOR_WAIT_NS;
    while (nova_aint_load(&_sleep_door_published) == 0) {
        if (uv_hrtime() >= deadline) {
            nova_aint_store(&_sleep_door_held, 0);
            fprintf(stderr, "nova: sleep door: no publish reached worker 0 while it "
                            "was held (5 s) — the fixture did not exercise the rule\n");
            fflush(stderr);
            return false;
        }
    }
    nova_aint_store(&_sleep_door_held, 0);
    /* Consume the signal that accompanied the publish. */
    uv_run(&w->loop, UV_RUN_NOWAIT);
    fprintf(stderr, "nova: sleep door: a wake was published to worker 0 and its "
                    "signal consumed after the drain\n");
    fflush(stderr);
    return true;
}

/* Rule V7: publish the token FIRST, then the signal. The order is the
 * contract: a sender that finds the token at its sleep decision knows a
 * publish happened before it, and searches again — whether or not the
 * signal still stands. Returns false when the pool is STOPPED and the
 * signal was refused (Rule V8); the token is still set, the worker's array
 * is retired and readable, so the count itself is harmless. */
static bool _worker_wake_send(NovaWorker* w) {
    __atomic_add_fetch(&w->wake_token, 1, __ATOMIC_ACQ_REL);
    if (nova_aint_load(&_pool_state) == NOVA_POOL_STOPPED) return false;
    nova_wake_signal(&w->wake_handle);
    return true;
}

/* Rule V7: enter / leave the search. The two transitions of the `searching`
 * word, each with its pair in `_nsearching`:
 *
 *   idle ──(no work found, passes left)──> searching : searching 0→1, _nsearching +1
 *   searching ──(work found | passes spent | stop)──> idle : searching 1→0,
 *              _nsearching -1, budget zeroed
 *
 * The owner is the only writer of `searching` and of the budget, so
 * enter/leave are plain; `_nsearching` is atomic because every worker
 * writes it. Leave happens BEFORE the token is taken at the sleep decision
 * (announce "not searching", then re-read the sources), the order the
 * table in `_worker_decide_sleep` relies on. */
/* Test door, point 7 (test_park_door.h): the late sleeper of a park
 * mutex's release. The caller saw `armed == 7`; only the arming fiber's
 * own release stops here. The hold ends when the word says a contender
 * sleeps on it (2), plus 100 ms for that sleeper to reach the kernel --
 * then the release goes on and must wake it. Inert without the fixture. */
#define NOVA_UNLOCK_DOOR_WAIT_NS 5000000000ULL
void _nova_test_park_mutex_unlock_door(int32_t* v) {
    if (__atomic_load_n(&_nova_test_park_door_state.scope, __ATOMIC_ACQUIRE) !=
        (void*)mco_running()) return;
    __atomic_store_n(&_nova_test_park_door_state.armed, 0, __ATOMIC_RELEASE);
    __atomic_store_n(&_nova_test_park_door_state.observations,
                     NOVA_TEST_PARK_DOOR_OBS_FIRED | NOVA_TEST_PARK_DOOR_OBS_HELD,
                     __ATOMIC_RELEASE);
    __atomic_store_n(&_nova_test_park_door_state.held, 1, __ATOMIC_RELEASE);
    uint64_t deadline = uv_hrtime() + NOVA_UNLOCK_DOOR_WAIT_NS;
    bool sleeper = false;
    while (uv_hrtime() < deadline) {
        if (__atomic_load_n(v, __ATOMIC_ACQUIRE) == 2) {
            sleeper = true;
            break;
        }
        uv_sleep(1);
    }
    if (sleeper) {
        uv_sleep(100);
    } else {
        fprintf(stderr, "nova: unlock door: no contender slept on the word while the "
                        "releaser was held (5 s) — the fixture did not exercise the rule\n");
        fflush(stderr);
    }
    __atomic_store_n(&_nova_test_park_door_state.held, 0, __ATOMIC_RELEASE);
    __atomic_store_n(&_nova_test_park_door_state.observations,
                     NOVA_TEST_PARK_DOOR_OBS_FIRED, __ATOMIC_RELEASE);
}

static void _worker_enter_search(NovaWorker* w) {
    nova_aint_store(&w->searching, 1);
    nova_aint_inc(&_nsearching);
}
static void _worker_leave_search(NovaWorker* w) {
    if (nova_aint_load(&w->searching)) {
        nova_aint_store(&w->searching, 0);
        nova_aint_fetch_sub_release(&_nsearching);
    }
    w->idle_passes   = 0;
    w->recheck_rounds = 0;
}

/* Rule V7 — the sleep rule. Called by the owner at "no work found", with
 * every source of the pass already drained. Returns false: do not sleep,
 * search again. Returns true: the worker may block in uv_run(UV_RUN_ONCE).
 *
 *   1. Search bound (Rule V4). While passes are left the worker is
 *      searching: steal / check again, no sleep.
 *   2. The passes are spent: leave the search (announce, then re-read).
 *   3. Undelivered wake-ups. Take the token. Non-zero — a publisher ran
 *      since the token was last taken: search again. This is the only
 *      thing that makes a signal spent before this point harmless.
 *   4. (a) Another worker is still searching: grant a bounded extra round.
 *   5. Otherwise sleep. A publish after step 3 leaves its signal pending,
 *      and uv_run(UV_RUN_ONCE) returns at once (libuv's async is level
 *      triggered: the signal byte stays in the pipe until the loop reads
 *      it) — the same argument as the stop re-check below. */
static bool _worker_decide_sleep(NovaWorker* w) {
    if (w->idle_passes < NOVA_WORKER_SEARCH_PASSES) {
        if (w->idle_passes == 0) _worker_enter_search(w);
        w->idle_passes++;
        return false;
    }
    uint32_t rounds = w->recheck_rounds;
    _worker_leave_search(w);
    if (nova_aint_load(&_sleep_door_armed)) (void)_sleep_door_play(w);
    if (__atomic_exchange_n(&w->wake_token, 0, __ATOMIC_ACQ_REL) != 0) return false;
    if (nova_aint_load(&_nsearching) > 0 && rounds < NOVA_WORKER_RECHECK_ROUNDS) {
        w->recheck_rounds = rounds + 1;
        return false;
    }
    return true;
}

/* Break the pump wait of every worker that is in one right now. Only a
 * waiting worker is signalled, and uv_async_send coalesces while its wake
 * handle is pending: at most one send per wait — not the every-completion
 * broadcast that plan83_6 rejected (nova_runtime_signal_main). The flag is
 * cleared by the owner before it leaves the wait, and the wake handle is
 * closed later on the same thread, so a handle is never signalled after its
 * close. */
static void _poke_pumping_workers(void) {
    if (nova_aint_load(&_pump_waiters) <= 0) return;
    int n = _n_workers;
    NovaWorker* ws = _workers;
    if (!ws || n <= 0) return;
    for (int i = 0; i < n; i++) {
        if (nova_aint_load(&_pool_state) == NOVA_POOL_STOPPED) break;
        if (__atomic_load_n(&ws[i].pump_waiting, __ATOMIC_ACQUIRE)) {
            _worker_wake_send(&ws[i]);
        }
    }
}

static void _worker_dispatch_ready(void* ctx, mco_coro* co) {
    NovaWorker* w = (NovaWorker*)ctx;
    if (_current_worker_id == w->id) {
        /* Plan 83.7 (2026-05-25): owner-thread wake → runnext priority
         * slot. Cache-warm handler chains (Go runnext + tokio LIFO slot).
         * Previous runnext (if any) flushes к deque tail — no loss.
         *
         * Same-thread access guaranteed by enclosing _current_worker_id
         * check → plain pointer, no atomic. */
        mco_coro* prev = w->runnext;
        w->runnext = co;
        if (prev) {
            nova_runq_put(&w->runq, &_nova_global_runq, prev);
        }
    } else {
        /* Cross-thread: queue under mutex, wake worker's uv loop. */
        nova_mutex_lock(&w->wake_mu);
        /* Rule V8: STOPPING still takes the wake (the stop tail of this
         * worker drains it and counts what never runs again); STOPPED
         * takes nothing. The state is read under the same wake_mu that
         * nova_runtime_shutdown holds when it closes the handle and
         * publishes STOPPED, so a wake accepted here is always followed by
         * a signal to a handle that is still open. The fiber is left IDLE
         * and never runs again — said, not dropped. */
        if (w->stopped || nova_aint_load(&_pool_state) == NOVA_POOL_STOPPED) {
            nova_mutex_unlock(&w->wake_mu);
            int n = (int)nova_aint_inc(&_pool_refused_wakes) + 1;
            fprintf(stderr,
                    "nova: wake refused: the worker pool is stopped, fiber %p "
                    "(homed on worker %d) never runs again [%d refused]\n",
                    (void*)co, w->id, n);
            fflush(stderr);
            return;
        }
        if (w->wake_pending_count >= w->wake_pending_cap) {
            int new_cap = w->wake_pending_cap > 0 ? w->wake_pending_cap * 2 : 8;
            w->wake_pending = (mco_coro**)realloc(w->wake_pending,
                                                   (size_t)new_cap * sizeof(mco_coro*));
            if (!w->wake_pending) abort();
            w->wake_pending_cap = new_cap;
        }
        w->wake_pending[w->wake_pending_count++] = co;
        _worker_wake_send(w);
        _sleep_door_note_publish(w);
        nova_mutex_unlock(&w->wake_mu);
    }
}

/* ─── presume-cas-gate window (221.1 №446/№447): shared TLS restore/save
 * hooks for `nova_resume_fiber` (fibers.h) — the ctx-based (`NovaSpawnCtxBase*`)
 * flavor, shared by all THREE ctx-based resume sites: the main loop below,
 * the cleanup-drain tail of the same function, and `_worker_run_one_fiber`.
 * `nova_supervised_step` (fibers.h) uses its OWN array-based hooks instead —
 * its fibers are indexed by (queue, slot), not by a NovaSpawnCtxBase*.
 *
 * This is the exact 3-branch restore that `_worker_main`'s main loop always
 * had (Plan 44.5/83.11/83.10.4) — including the "displaced fiber" branch
 * (`_nova_worker_slot <= -2`, Plan 83.11 STALE-slot fix) that
 * `_worker_run_one_fiber` was previously MISSING (a second, narrower
 * instance of the "convention on N sites, not structure" pattern found
 * while unifying — that call site now gets the full, correct restore too). */
static void _nova_resume_restore_ctx_tls(void* vctx) {
    NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)vctx;
    if (base && base->_nova_worker_slot >= 0 && base->_nova_fiber_scope) {
        /* Preamble already ran: restore home scope + saved TLS. */
        _nova_active_scope  = base->_nova_fiber_scope;
        _nova_active_slot   = base->_nova_worker_slot;
        _nova_fail_top      = base->_nova_saved_fail_top;
        _nova_interrupt_top = base->_nova_saved_interrupt_top;
        _nova_current_handler_iframe  = base->_nova_saved_handler_iframe;
        _nova_active_finalizer_stack  = base->_nova_saved_finalizer_stack;
        NovaFiberQueue* fscope = base->_nova_fiber_scope;
        int fslot = base->_nova_worker_slot;
        if (fslot < __atomic_load_n(&fscope->count, __ATOMIC_ACQUIRE) && fscope->fiber_effect_snapshot[fslot]) {
            nova_effect_snapshot_restore(fscope->fiber_effect_snapshot[fslot]);
        }
        /* Plan 201 trace-per-fiber: point at this fiber's OWN persistent
         * error-diag bucket regardless of which OS thread resumes it. */
        if (fslot < __atomic_load_n(&fscope->count, __ATOMIC_ACQUIRE) && fscope->fiber_error_state[fslot]) {
            _nova_error_state_p = fscope->fiber_error_state[fslot];
        }
    } else if (base && base->_nova_worker_slot <= -2 && base->_nova_fiber_scope) {
        /* Plan 83.11 fix: displaced fiber (slot=-2 sentinel set by close_cb
         * Fix B). Preamble ran, but slot was invalidated (STALE race).
         * Restore home scope + TLS so the fiber sees the correct scope when
         * it finishes sleeping and exits. */
        _nova_active_scope  = base->_nova_fiber_scope;
        _nova_active_slot   = -1;  /* slot is invalidated — no valid slot */
        _nova_fail_top      = base->_nova_saved_fail_top;
        _nova_interrupt_top = base->_nova_saved_interrupt_top;
        _nova_current_handler_iframe  = base->_nova_saved_handler_iframe;
        _nova_active_finalizer_stack  = base->_nova_saved_finalizer_stack;
        /* Effect snapshot: slot is -1, skip snapshot restore (fiber is exiting soon). */
    } else if (base) {
        /* #2583: a nested join can dispatch a new fiber while the caller's
         * lexical scope is active. Its queue has no worker wake dispatcher.
         * Bind the preamble to this worker before it allocates the home slot.
         * nova_resume_fiber restores the caller's scope and slot on return. */
        _nova_active_scope = &_workers[_current_worker_id].scope;
        _nova_active_slot = -1;
        _nova_fail_top      = base->_nova_saved_fail_top;
        _nova_interrupt_top = base->_nova_saved_interrupt_top;
        _nova_current_handler_iframe  = base->_nova_saved_handler_iframe;
        _nova_active_finalizer_stack  = base->_nova_saved_finalizer_stack;
        /* Plan 83.10.4 Ф.3: restore spawn-time handler snapshot so fiber
         * sees parent's effect handlers on its FIRST run (before preamble). */
        if (base->_nova_init_snapshot) {
            nova_effect_snapshot_restore(base->_nova_init_snapshot);
        }
    }
}

static void _nova_resume_save_ctx_tls(void* vctx) {
    NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)vctx;
    if (!base) return;
    base->_nova_saved_fail_top      = _nova_fail_top;
    base->_nova_saved_interrupt_top = _nova_interrupt_top;
    base->_nova_saved_handler_iframe = _nova_current_handler_iframe;
    base->_nova_saved_finalizer_stack = _nova_active_finalizer_stack;
    /* Plan 83.4.2 Ф.2: save fiber's current handler-state (с учётом
     * with-блоков push/pop сделанных fiber'ом во время выполнения) обратно
     * в home scope's snapshot. */
    if (base->_nova_fiber_scope && base->_nova_worker_slot >= 0) {
        NovaFiberQueue* fscope = base->_nova_fiber_scope;
        int fslot = base->_nova_worker_slot;
        if (fslot < __atomic_load_n(&fscope->count, __ATOMIC_ACQUIRE) && fscope->fiber_effect_snapshot[fslot]) {
            nova_effect_snapshot_save(fscope->fiber_effect_snapshot[fslot]);
        }
    }
}

/* Rule V8 — ONE post-resume classification for all three ctx-based resume
 * sites (the main loop below, its stop tail and _worker_run_one_fiber used
 * to carry three copies that had drifted apart). Caller passes an outcome
 * with `ro.owned == true` and must not touch `co` otherwise.
 *
 * `draining` is the stop tail. Nothing the tail takes off a queue goes back:
 * the tail re-queues nothing and services no timers, so a fiber that parks
 * or yields there is abandoned. It is COUNTED (the report is printed by
 * nova_runtime_shutdown after the join), never re-pushed and never left in
 * an unaccounted queue. */
static void _worker_after_resume(NovaWorker* w, mco_coro* co, NovaResumeOutcome ro,
                                 int draining) {
    if (ro.dead) {
        /* Plan 83.4.5.8 (2026-05-24): grab ctx pointer ДО mco_destroy
         * (destroy frees co, не ctx — separate allocations). All ctx
         * allocated через nova_alloc_uncollectable под armed M:N
         * (codegen emit_spawn / emit_detach choice based on
         * nova_runtime_is_initialized()). Free здесь — гарантирует
         * lifecycle ends точно когда fiber finishes.
         *
         * Snapshot adoption note (init_snapshot): moved to
         * scope->fiber_effect_snapshot[slot] by the preamble; nothing
         * to free here (see nova_scope_sweep_dead_child doc). */
        NovaSpawnCtxBase* dead_ctx = (NovaSpawnCtxBase*)mco_get_user_data(co);
        owner_release_pin(co, dead_ctx);
        nova_fiber_state_store(co, NOVA_FIBER_STATE_DEAD);
        mco_destroy(co);
        if (dead_ctx) {
            /* Plan 83.6: route через pool release. base->_nova_pool_size
             * decides: pool route (size > 0, push back) либо direct
             * Boehm free (size == 0).
             * Plan 173.0 Ф.3 (A3.3, R1-guard): UNLESS this child failed
             * under a supervised parent — then retain the ctx instead
             * of releasing/recycling it (nova_scope_retain_or_release_
             * child, fibers.h); nova_supervised_run_impl's decision-loop
             * frees it later, after the failure has been observed. */
            /* [196.6 / D466 §6 class]: unified sweep — retain/release +
             * pending_sweeps release-decrement (scope-lifetime fence). */
            nova_scope_sweep_dead_child(dead_ctx);
        }
    } else if (ro.parked) {
        /* Parked: nova_sched_park уже store'ил PARKED state. dispatch_ready
         * (through the wake CAS PARKED→IDLE) handles requeue + state. */
        if (draining) w->stop_abandoned++;
    } else {
        /* Yielded (mco_status is MCO_SUSPENDED — the only other
         * possibility for a fiber we just resumed ourselves): cooperative
         * yield (preemption or runtime.yield) → RUNNING → IDLE. In the
         * main loop the fiber goes to the yielded-FIFO, NOT the deque:
         * re-pushing to the LIFO deque would make the worker immediately
         * re-pop the same fiber, starving every peer below it (Plan 44.7).
         * §447: IDLE is stored only when NOT parked — a genuinely parked
         * fiber's PARKED state must survive, the waker's CAS PARKED→IDLE
         * is the only legal transition out of it. */
        nova_fiber_state_store(co, NOVA_FIBER_STATE_IDLE);
        if (draining) {
            w->stop_abandoned++;
        } else {
            _worker_yielded_push(w, co);
        }
    }
}

/* Two fibers can wake each other into runnext indefinitely. Give each
 * FIFO a separate first pick in the existing 61-pass cycle, so even a
 * continuously busy overflow queue cannot mask a new child or a timer
 * wake in the local ring. Leave runnext intact on a successful poll. */
static mco_coro* _worker_pick_priority(NovaWorker* w) {
    mco_coro* co = NULL;
    switch (++w->sched_tick % 61) {
    case 0:  co = nova_globrunq_get_one(&_nova_global_runq); break;
    case 20: co = nova_runq_get(&w->runq); break;
    case 40: co = _worker_yielded_pop(w); break;
    }
    if (!co && w->runnext) {
        co = w->runnext;
        w->runnext = NULL;
    }
    return co;
}

static void _worker_main(void* arg) {
    NovaWorker* w = (NovaWorker*)arg;
    _current_worker_id = w->id;

    /* Plan 44.6 Layer 3: per-worker libuv loop visible через TLS.
     * Все timer/handle registrations в этом thread'е (Time.sleep,
     * channels Time.after) пойдут на &w->loop, не на main thread's
     * nova_evloop(). Без этого fiber park'ается на main loop'е, но
     * worker крутит свой uv_run — callback никогда не fire'нет на
     * worker'е, fiber hangs permanently. */
    _nova_current_loop = &w->loop;

    /* Plan 44.5 Layer 4+5: register thread с Boehm GC.
     * Required для workers — без register Boehm STW walker skips thread stack,
     * GC objects referenced only from worker stack → premature collect → SIGSEGV.
     * All platforms: vcpkg bdwgc built with -DGC_THREADS; client passes same flag. */
#ifdef NOVA_GC_THREADS_REGISTER
    /* [M-gc-thread-register-duplicate-unregister]: wrapper remembers
     * per-thread whether registration was explicit (GC_SUCCESS) —
     * GC_unregister_my_thread is legal ONLY for such a thread (gc.h
     * contract). uv_thread_create does NOT go through the gc.h
     * CreateThread macro, so the raw call reports GC_SUCCESS here
     * (measured 17/17); a thread created via the macro path would
     * report GC_DUPLICATE, and the old unconditional unregister at
     * worker exit would then corrupt the collector's thread table
     * (C-harness repro: docs/plans/repro/megacu-sigsegv-gc-roots/). */
    (void)nova_gc_register_my_thread();
#endif
#if NOVA_FIBER_ARENA_ENABLED
    /* [M-mn-spawnctx-corruption-cancel-wake]: native-стек воркера в реестр
     * GC push_other_roots-колбэка (POSIX; Windows/non-Boehm — no-op). */
    nova_fiber_arena_register_native_stack();
#endif

    /* Per-worker TLS: _nova_active_scope указывает на own scope.
     * Объявлены в fibers.h cross-platform; здесь только set. */
    _nova_active_scope = &w->scope;
    _nova_active_slot  = -1;

    /* Plan 83.10.4 Ф.3 [M-83.10.1-per-fiber-handler-tls-race]:
     * Initialize per-thread effect registry for this worker.
     *
     * _nova_effect_registry is now __declspec(thread) / __thread so each
     * worker gets its own zero-initialized registry. Here we populate it
     * with THIS thread's TLS addresses (which differ from main thread's
     * addresses — Windows TLS: each thread has distinct copy of __thread
     * vars at TEB+offset, only OFFSET is fixed, not the absolute address).
     *
     * Without this registration, nova_effect_snapshot_restore() on the
     * worker would write to the main thread's _nova_handler_* copies
     * (those addresses were registered by nova_fn_main), leaving the
     * worker's TLS handlers at NULL. Fiber would then see no handler.
     *
     * Registration order must match nova_fn_main to keep snapshot indices
     * consistent (index 0 = Fail, ...everything else exactly as
     * `_nova_register_effects_fn` — generated `_nova_register_all_effects_`
     * — orders it). save/restore iterate by index, so ORDER must be the
     * same everywhere.
     *
     * Plan 175 Ф.2-v3 [regression fix]: `_nova_handler_Time` explicit
     * hardcoded registration REMOVED from this worker-thread path — Time is
     * no longer a builtin special-cased ahead of user effects (it flows
     * through the same generic `effect_schemas`-driven loop as everything
     * else now, see emit_c.rs `emit_user_effect_registrations`). Leaving it
     * hardcoded HERE while the main-thread path (`emit_main_wrapper`)
     * dropped its own matching explicit line put Time at index 1 on worker
     * threads but at its alphabetical generic-loop position on the main
     * thread — a snapshot-index MISMATCH between threads (silently swaps
     * which slot Application/Time/other-effects' inherited handler value
     * lands in for a fiber stolen onto a worker) — caught by
     * spec_tests/conformance/app_effect_basic_t8_1 (child fiber inherited
     * the WRONG Application handler). Registering Time ONLY via the one
     * generic function below, on BOTH main and worker threads, keeps the
     * index assignment single-sourced and consistent everywhere. */
    /* Registry 221.1 №1916 (D63 runtime barrier): the `forbid` chain head
     * is the FIRST storage `_nova_register_all_effects_` registers on the
     * main thread, so it must be the first one here too -- the snapshot is
     * indexed by registration order, and a worker that put it anywhere
     * else restored some handler's vtable into the chain head (SIGSEGV in
     * `nova_forbid_blocked`, caught by scope_multierror_test). */
    nova_register_effect_storage(nova_forbid_top_slot());
    nova_register_effect_storage((void**)&_nova_handler_Fail);
    /* User-defined effects (and now Time) registered via function pointer
     * set by generated code in nova_fn_main.
     *
     * [M-worker-effects-fn-startup-race] (Plan 259 Слой 2, 2026-08-09):
     * Current codegen publishes the registrar before auto-arm can start
     * any worker. Older generated C and embedded seeds assigned it after
     * auto-arm. Keep the bounded wait for those callers. */
    {
        void (*fn)(void) = NULL;
        for (int _wait_iters = 0; _wait_iters < 2000; _wait_iters++) {
            fn = __atomic_load_n(&_nova_register_effects_fn, __ATOMIC_ACQUIRE);
            if (fn) break;
            uv_sleep(1);
        }
        if (fn) {
            fn();
        } else {
            /* Should never happen in practice (see comment above) — degrade
             * the same way the pre-259 NULL-guard always did: only Fail is
             * registered, loudly, not silently (bootstrap safety net). */
            fprintf(stderr,
                "nova: worker effects registration timed out waiting for "
                "_nova_register_effects_fn (2s) — only Fail registered for "
                "this worker; user effect handlers may misresolve on it.\n");
        }
    }

    /* Plan 44.7: point this worker thread's preemption TLS at its own
     * preempt_flag. Codegen safepoints (nova_preempt_check) dereference
     * `_nova_preempt_ptr` to read the LIVE flag set by sysmon. A fiber
     * always runs on exactly one worker thread, so the ptr always refers
     * to "the worker I'm currently on" — survives work-stealing migration. */
    _nova_preempt_ptr = &w->preempt_flag;

    /* Plan 82 Ф.3: создать fiber-арену этого worker'а заранее. Это
     * регистрирует её (и native-стек worker'а) в глобальном списке арен
     * → GC-колбэк (fiber_arena_win.c) сканирует fiber-стеки И
     * «подвешенный» scheduler-стек КАЖДОГО worker'а, не только тех, что
     * успели сделать spawn. */
#if NOVA_FIBER_ARENA_ENABLED
    nova_fiber_arena_init();
#endif

    while (!nova_abool_load(&w->stop)) {
        /* Rule V7: take the wake tokens at the head of every pass — the
         * "receipt" half of the token. Whatever was published before this
         * exchange is visible to the drains of THIS pass (the publisher
         * adds the token after its publish, ACQ_REL on both sides); from
         * here on a new token can only mean a publish this pass has not
         * seen, and the sleep decision takes it. Taking here also keeps the
         * counter bounded: a worker that stays busy does not pile tokens
         * up. */
        (void)__atomic_exchange_n(&w->wake_token, 0, __ATOMIC_ACQ_REL);

        /* (0) Service the worker's libuv loop non-blockingly EVERY iteration.
         *
         * Plan 44.7: this is mandatory once preemption exists. A CPU-bound
         * fiber that gets preempted is re-pushed to the deque and (LIFO)
         * immediately re-popped — so the deque is never empty and the old
         * "uv_run only when idle" path would never run. Timer/async callbacks
         * (Time.sleep wakeups, channel Time.after, cross-worker async) would
         * then never fire → parked fibers never resume → deadlock.
         * UV_RUN_NOWAIT processes whatever is ready and returns at once;
         * with nothing ready it is a cheap poll(0). */
        uv_run(&w->loop, UV_RUN_NOWAIT);
        nova_owner_pump();

        /* (1) Drain cross-thread wake queue (fibers re-queued after park).
         * Done after uv_run so same-thread timer dispatches (which push
         * straight to the deque) and cross-thread ones are both visible. */
        nova_mutex_lock(&w->wake_mu);
        for (int i = 0; i < w->wake_pending_count; i++) {
            nova_runq_put(&w->runq, &_nova_global_runq, w->wake_pending[i]);
        }
        w->wake_pending_count = 0;
        nova_mutex_unlock(&w->wake_mu);

        mco_coro* co = _worker_pick_priority(w);

        /* (2) Plan 83-go-cmn Ф.1: local fixed ring — owner FIFO get (was
         * Chase-Lev LIFO pop; FIFO is correctness-preserving, timing only —
         * runnext remains the LIFO fast slot). Свежие spawn'ы + разбуженные. */
        if (!co) {
            co = nova_runq_get(&w->runq);
        }

        /* (2.5) Plan 44.7: yielded-FIFO — кооперативно вытесненные fiber'ы.
         * После ring, до steal: своя preempted-работа продвигается, но
         * уступает свежим/разбуженным. FIFO → честный round-robin между
         * несколькими CPU-bound fiber'ами. */
        if (!co) {
            co = _worker_yielded_pop(w);
        }

        /* (2.7) Plan 83-go-cmn Ф.1: drain the global overflow queue — fibers
         * spilled by nova_runq_put_slow when some worker's ring filled (>CAP).
         * MUST run as a consumer here, else overflow fibers strand forever →
         * pending_remote never reaches 0 → deterministic supervised hang. */
        if (!co) {
            co = nova_globrunq_get_one(&_nova_global_runq);
        }

        /* (3) Idle — try steal у соседей (steal-half from their ring head).
         * Plan 83-go-cmn Ф.4: randomized victim START (xorshift32) so all idle
         * workers don't scan from worker 0 first (thundering herd on one victim);
         * wrap-around still covers every peer exactly once. Owner-only RNG. */
        if (!co) {
            if (w->steal_rng == 0)
                w->steal_rng = (uint32_t)(w->id + 1) * 2654435761u;
            uint32_t r = w->steal_rng;
            r ^= r << 13; r ^= r >> 17; r ^= r << 5;   /* xorshift32 */
            w->steal_rng = r;
            int start = (_n_workers > 0) ? (int)(r % (uint32_t)_n_workers) : 0;
            for (int k = 0; k < _n_workers; k++) {
                int i = (start + k) % _n_workers;
                if (i == w->id) continue;
                co = nova_runq_steal(&w->runq, &_workers[i].runq);
                if (co) break;
            }
        }

        /* [INV-GUARD: check-main-fiber-invariant.sh] The root main fiber must
         * never migrate to a worker OS
         * thread or enter the worker global run queue. This
         * post-steal re-poll is worker-only; preserve that separation if the
         * scheduler queues or steals are refactored.
         * (3.5) Plan 83-go-cmn Ф.4: ONE post-steal global re-poll — a fiber may
         * have spilled into _nova_global_runq DURING the steal scan (which walks
         * every peer). Cheap single check before parking; no spin. */
        if (!co) {
            co = nova_globrunq_get_one(&_nova_global_runq);
        }

        /* (4) Still nothing — block в libuv (own loop) до cross-worker wake.
         * UV_RUN_ONCE: wait for at least one event (timer fire, async send),
         * then return — loop checks wake_pending at next iteration start.
         *
         * ПОТЕРЯННАЯ ПОБУДКА НА ОСТАНОВКЕ (№694, 2026-08-16). `w->stop`
         * читается ТОЛЬКО в заголовке `while`, а между этой проверкой и
         * блокировкой здесь стоит шаг (0) с `uv_run(NOWAIT)`. Гонка:
         *
         *   воркер: проверил !stop (ещё false) ─────┐
         *   main:   store(stop,true); async_send    │
         *   воркер: (0) uv_run(NOWAIT) СЪЕДАЕТ этот async
         *   воркер: работы нет → (4) блокируется НАВСЕГДА
         *
         * Побудка потрачена на шаге (0), новой не будет: остановка шлёт
         * async ровно один раз на воркера. `nova_runtime_shutdown` встаёт
         * на `uv_thread_join` этого воркера, и процесс не завершается —
         * при 16 воркерах ловилось 6 раз на 500 запусков ОБЫЧНОЙ программы
         * (`println` без единого spawn), при 8 и меньше — ни разу на 400.
         *
         * ПОЧЕМУ ПЕРЕПРОВЕРКА ЗАКРЫВАЕТ ГОНКУ ПОЛНОСТЬЮ, а не сужает окно:
         * `nova_abool_store` — RELEASE, `nova_abool_load` — ACQUIRE
         * (`sync.h:192,196`). Если async съеден на шаге (0), то посылка
         * произошла-до съедания, а запись `stop` — до посылки; acquire-
         * загрузка здесь ОБЯЗАНА увидеть true. Если же async ещё не съеден,
         * он висит готовым, и `uv_run(UV_RUN_ONCE)` вернётся немедленно.
         * Третьего случая нет.
         *
         * Только `stop` и нуждается в перепроводке: остальные побудки
         * (`wake_pending`, глобальная очередь) шлют async ПОСЛЕ того, как
         * шаг (0) этой итерации уже отработал, поэтому их событие доживает
         * до блокировки.
         *
         *
         * Rule V7 (2026-12-08): the stop re-check stays, but it is no longer
         * the only guard. Whether the worker sleeps is decided by
         * `_worker_decide_sleep`: a bounded search first (the searching
         * counter), then the announcement "not searching", then the wake
         * token. The token also closes the case one re-check could not: the
         * signal was sent, but step (0) consumed it AFTER the last drain of
         * this pass. */
        if (!co) {
            if (nova_abool_load(&w->stop)) break;
            if (!_worker_decide_sleep(w)) continue;
            /* The door / the token loop above may have taken time. */
            if (nova_abool_load(&w->stop)) break;
            uv_run(&w->loop, UV_RUN_ONCE);
            continue;
        }
        _worker_leave_search(w);

        /* (5) Run fiber.
         *
         * Plan 83.11 Phase B: track first-run fiber lifecycle.
         * A first-run fiber has _nova_worker_slot < 0 (preamble not yet run).
         * If first_pop < inc at watchdog time, a fiber was never popped.
         * If first_cas_lost > 0, CAS failed on first run — impossible for fresh fiber. */
        /* Plan 44.5 Layer 5 fix: save/restore _nova_fail_top, _nova_interrupt_top,
         * and _nova_active_slot per fiber — mirrors nova_supervised_step behavior.
         *
         * Bug without this: fiber F1 parks (fail-top = &_ff_F1). Fiber F2 runs
         * and parks (fail-top = &_ff_F2 → &_ff_F1). F1 resumes and throws →
         * longjmp(&_ff_F2->jmp) → cross-stack jump into F2's suspended coroutine
         * → SIGSEGV / STATUS_ACCESS_VIOLATION.
         *
         * Also fixes stale _nova_active_slot: without restore, _nova_active_slot
         * = previous fiber's slot (or -1) when fiber resumes, causing wrong slot
         * in channel ops on second+ park. */
        NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);

        /* Plan 44.7: preemption hand-off. Clear the preempt flag so each
         * fiber starts its slice clean, and stamp `current_fiber_start` so
         * sysmon can detect an overrun. The running fiber reads the LIVE
         * flag via `_nova_preempt_ptr` (set once in _worker_main) at every
         * codegen safepoint — no stale snapshot. */
        __atomic_store_n(&w->preempt_flag, 0, __ATOMIC_RELAXED);  /* [M-211-preempt-flag-plain-race] */
        __atomic_store_n(&w->current_fiber_start, uv_hrtime(), __ATOMIC_RELAXED);

        /* presume-cas-gate (221.1 №446/№447): THE single resume call in the
         * runtime — restores this fiber's own TLS (fail-top chain, active
         * scope/slot incl. Plan 44.5 work-stealing home-scope fix, Plan
         * 201 error-diag bucket, Plan 83.4.2 handler-snapshot), CAS-gates
         * IDLE→RUNNING (Plan 83.4.5.7 double-resume guard), calls
         * mco_resume exactly once, restores the outer (worker-loop) TLS,
         * and classifies dead/parked — all inside fibers.h::nova_resume_fiber.
         * `ro.owned == false` covers BOTH the CAS-loser case (another
         * thread holds RUNNING right now) AND the №446 case (co was not
         * even MCO_SUSPENDED at entry — a duplicate pop of an already-dead
         * co, source: wake_pending duplicate-push / cross-worker steal
         * races documented at `_worker_dispatch_ready` above): either way
         * the caller MUST NOT touch `co` again — no destroy, no sweep, no
         * state-store, no further mco_status read. */
        NovaResumeOutcome ro = nova_resume_fiber(co, base,
            _nova_resume_restore_ctx_tls, _nova_resume_save_ctx_tls);

        /* Fiber returned to the loop — clear the overrun timestamp so an
         * idle worker is never marked for preemption. */
        __atomic_store_n(&w->current_fiber_start, 0, __ATOMIC_RELAXED);

        if (!ro.owned) {
            /* Not ours to dispose (CAS lost, or co wasn't even SUSPENDED —
             * see doc-comment above). Don't touch co further. */
            continue;
        }

        _worker_after_resume(w, co, ro, 0);
    }
    /* Rule V7: a `break` out of the loop head can leave the worker counted
     * as searching — leave the search before the stop tail. */
    _worker_leave_search(w);

    /* Cleanup — drain remaining items в deque + yielded-FIFO + runnext
     * (Plan 44.7, Plan 83.7).
     * Plan 83.4.5.7 (2026-05-23): CAS-guard для double-resume race.
     * Plan 83.4.5.8 (2026-05-24): free uncollectable ctx после mco_destroy.
     * Plan 83.7 (2026-05-25): drain runnext priority slot.
     * Rule V8: wake_pending too. The list is the arrival queue of every
     * cross-thread wake and every worker-bound spawn; a worker that sees
     * `stop` before its next loop head used to leave it unclaimed and
     * nova_runtime_shutdown freed it silently. An entry pushed after this
     * tail's last look is counted by nova_runtime_shutdown under wake_mu. */
    while (true) {
        mco_coro* co = NULL;
        if (w->runnext) {
            co = w->runnext;
            w->runnext = NULL;
        }
        if (!co) co = nova_runq_get(&w->runq);
        if (!co) co = _worker_yielded_pop(w);
        if (!co) co = nova_globrunq_get_one(&_nova_global_runq); /* Ф.1: drain overflow */
        if (!co) {
            nova_mutex_lock(&w->wake_mu);
            if (w->wake_pending_count > 0) {
                co = w->wake_pending[0];
                w->wake_pending_count--;
                memmove(w->wake_pending, w->wake_pending + 1,
                        (size_t)w->wake_pending_count * sizeof(mco_coro*));
            }
            nova_mutex_unlock(&w->wake_mu);
        }
        if (!co) break;
        /* Same slice start as the main loop (Plan 44.7): a clean preempt
         * flag. Without the store a flag sysmon raised for the last
         * main-loop fiber survived the exit from the loop, and the first
         * fiber resumed here yielded at its first safepoint. */
        __atomic_store_n(&w->preempt_flag, 0, __ATOMIC_RELAXED);  /* [M-211-preempt-flag-plain-race] */
        __atomic_store_n(&w->current_fiber_start, uv_hrtime(), __ATOMIC_RELAXED);

        /* presume-cas-gate (221.1 №446/№447): same unified resume as the
         * main loop above — this closes TWO bugs this drain tail used to
         * have on its own:
         *  №446 — the old code's dead-check was gated on `mco_status(co)`
         *    alone, not on "did we actually win the CAS this iteration",
         *    so a duplicate pop of an already-dead co (same source as the
         *    main-loop bug) fell through to a SECOND mco_destroy + sweep.
         *  №447 — the old code restored NO TLS at all before mco_resume
         *    (fail_top/interrupt_top/active_scope+slot/effect-snapshot —
         *    §10 mn-coding-conventions.md) and unconditionally overwrote
         *    PARKED with IDLE post-resume; `nova_resume_fiber` restores
         *    the fiber's own TLS via the SAME ctx-based hooks the main
         *    loop uses, and `ro.parked` here gates the state-store exactly
         *    like the main loop and `_worker_run_one_fiber` already did. */
        NovaSpawnCtxBase* drain_base = (NovaSpawnCtxBase*)mco_get_user_data(co);
        NovaResumeOutcome ro = nova_resume_fiber(co, drain_base,
            _nova_resume_restore_ctx_tls, _nova_resume_save_ctx_tls);

        __atomic_store_n(&w->current_fiber_start, 0, __ATOMIC_RELAXED);

        if (!ro.owned) {
            /* CAS lost, or co wasn't even SUSPENDED (duplicate pop) — not
             * ours to dispose. Don't touch co further. */
            continue;
        }
        _worker_after_resume(w, co, ro, 1);
    }
    _nova_active_slot = -1;
    /* Rule V8: close the thread-local diagnostic timer while this thread
     * and its TLS are alive. nova_runtime_shutdown runs this worker's loop
     * once more after the join; a timer handle left in the dead TLS block
     * made that run read freed memory (fibers.h, _nova_idledump_thread_exit). */
    nova_thread_slots_close();
    if (local_owner.generation) nova_owner_leave();
    _nova_idledump_thread_exit();
    /* Plan 44.7: worker thread exiting — its preempt_flag (in NovaWorker,
     * freed by shutdown) must not be dereferenced again. */
    _nova_preempt_ptr = NULL;

    /* Plan 82 Ф.3: отвязать TLS-указатель арены ДО GC_unregister — пока
     * поток ещё GC-зарегистрирован, STW его suspend'ит, исключая гонку с
     * GC-колбэком, обходящим список арен. Память арены освободит
     * nova_runtime_shutdown::nova_fiber_arena_release_retired после join. */
#if NOVA_FIBER_ARENA_ENABLED
    /* [M-mn-spawnctx-corruption-cancel-wake]: снять native-стек из реестра
     * ДО GC_unregister (симметрия с регистрацией на входе). */
    nova_fiber_arena_unregister_native_stack();
    nova_fiber_arena_thread_exit();
#endif
    /* 221.1 №1857: this thread's handler slots leave the GC roots before its TLS
     * block does (effects.h, "THE HANDLER SLOTS OF EVERY THREAD ARE GC ROOTS"). */
    nova_effect_roots_retract();

#ifdef NOVA_GC_THREADS_REGISTER
    /* [M-gc-thread-register-duplicate-unregister]: only if THIS thread
     * registered explicitly (GC_SUCCESS) — see alloc_boehm.c. */
    nova_gc_unregister_my_thread();
#endif
}

/* Plan 52 Ф.22: per-process random seed для SipHash.
 * Lazy-init на первом hash-вызове через atomic flag (idempotent,
 * thread-safe). Cryptographically secure: BCryptGenRandom на Windows,
 * getrandom() на Linux, getentropy() на macOS. Если RNG fails — abort (без random seed
 * мы не лучше чем без SipHash; падать лучше чем silent vulnerability).
 *
 * Decl extern в nova_rt.h, definition здесь — ровно одна копия. */
uint64_t nova_hash_seed_k0 = 0;
uint64_t nova_hash_seed_k1 = 0;

/* Plan 244 Ф.2: nvchan `select` waiter-pool stats — the ONE definition
 * (declared extern in channels.h; a header `static` would split the
 * counters across the parts of a split CU). */
nova_atomic_int _nova_select_pool_takes;
nova_atomic_int _nova_select_pool_misses;

/* Rooted slow-select catalogue shared by all generated translation units. */
NovaSelectReceiveRegistration* _nova_select_receive[NOVA_SELECT_RECEIVE_BUCKETS];
static uv_once_t select_receive_mutex_once = UV_ONCE_INIT;
static uv_mutex_t select_receive_mutex;

static void select_receive_mutex_init(void) {
    if (uv_mutex_init(&select_receive_mutex) != 0) abort();
}

void nova_select_receive_lock(void) {
    uv_once(&select_receive_mutex_once, select_receive_mutex_init);
    uv_mutex_lock(&select_receive_mutex);
}

void nova_select_receive_unlock(void) {
    uv_mutex_unlock(&select_receive_mutex);
}
uint64_t _nova_select_receive_generation;

/* Called under the catalogue lock before its first publication. Boehm
 * does not scan BSS. This process-lifetime array stays registered across
 * runtime shutdown and reinitialization; unlink and close retire individual
 * entries, and pooled entries drop their frame and arbiter references. */
void nova_select_receive_register_gc_root(void) {
#ifdef NOVA_GC_BOEHM
    static bool registered = false;
    if (!registered) {
        nova_gc_add_root(_nova_select_receive,
                         _nova_select_receive + NOVA_SELECT_RECEIVE_BUCKETS);
        registered = true;
    }
#endif
}


static void nvchan_catalogue_require(NovaSelectReceiveStatus status) {
    if (status != NOVA_SELECT_RECEIVE_OK) {
        fprintf(stderr, "nova: invalid linked select operation (%d)\n", (int)status);
        abort();
    }
}

nova_int nvchan_catalogue_link(nova_int id, nova_int gen, nova_int arm, const nova_byte* type, nova_int size) {
    nvchan_catalogue_require(nova_select_receive_link(id, gen, arm, (const char*)type, size));
    return 0;
}

nova_int nvchan_catalogue_link_send(nova_int id, nova_int gen, nova_int arm, const nova_byte* type, nova_int size) {
    nvchan_catalogue_require(nova_select_link(id, gen, arm, (const char*)type, size, true));
    return 0;
}

nova_int nvchan_catalogue_copy_send(nova_int id, nova_int gen, nova_int arm, nova_byte* value, nova_int size) {
    nvchan_catalogue_require(nova_select_send_copy(id, gen, arm, value, size));
    return 0;
}

nova_int nvchan_catalogue_publish_send(nova_int id, nova_int gen, nova_int arm) {
    nvchan_catalogue_require(nova_select_receive_write_checked(id, gen, arm, NULL, NULL, 0, true, true));
    return 0;
}

nova_int nvchan_catalogue_unlink(nova_int id, nova_int gen, nova_int arm) {
    nvchan_catalogue_require(nova_select_receive_unlink(id, gen, arm));
    return 0;
}

nova_bool nvchan_catalogue_claim(nova_int id, nova_int gen, nova_int arm) {
    NovaSelectReceiveStatus status = nova_select_receive_claim(id, gen, arm);
    if (status == NOVA_SELECT_RECEIVE_BUSY) return false;
    nvchan_catalogue_require(status);
    return true;
}

/* Coordinate the last closed arm with attempts whose ring read lost a race. */
static void nvchan_catalogue_maybe_all_dead(nova_int id, nova_int gen, nova_int arm, bool count) {
    NovaFiberQueue* scope = NULL;
    int slot = -1;
    mco_coro* waiter = NULL;
    nova_select_receive_lock();
    NovaSelectReceiveRegistration* r = *nova_select_receive_find(id);
    NovaSelectReceiveStatus status = NOVA_SELECT_RECEIVE_STALE;
    if (r && r->generation == (uint64_t)gen) {
        status = NOVA_SELECT_RECEIVE_BAD_ARM;
        if (arm >= 0 && (size_t)arm < r->arm_count && r->arbiter.dead && r->arbiter.arms) {
            status = NOVA_SELECT_RECEIVE_NOT_LINKED;
            if (r->arms[arm].state == NOVA_SELECT_ARM_LINKED) {
                status = NOVA_SELECT_RECEIVE_OK;
                if (count) __atomic_add_fetch(r->arbiter.dead, 1, __ATOMIC_SEQ_CST);
                nova_int n = __atomic_load_n(r->arbiter.arms, __ATOMIC_SEQ_CST);
                nova_int pending = -1;
                if (n > 0 && __atomic_load_n(r->arbiter.dead, __ATOMIC_SEQ_CST) >= n &&
                    __atomic_compare_exchange_n(r->arbiter.state, &pending, -4,
                                                false, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST)) {
                    scope = r->arbiter.scope;
                    slot = r->arbiter.slot;
                    waiter = r->waiter;
                }
            }
        }
    }
    nova_select_receive_unlock();
    nvchan_catalogue_require(status);
    nova_sched_wake_expected(scope, slot, waiter);
}

nova_int nvchan_catalogue_retry(nova_int id, nova_int gen, nova_int arm) {
    nvchan_catalogue_require(nova_select_receive_retry(id, gen, arm));
    nvchan_catalogue_maybe_all_dead(id, gen, arm, false);
    return 0;
}

nova_int nvchan_catalogue_write(nova_int id, nova_int gen, nova_int arm, const nova_byte* value, nova_int size) {
    nvchan_catalogue_require(nova_select_receive_write_checked(id, gen, arm, NULL, value, size, true, false));
    return 0;
}

nova_int nvchan_catalogue_dead(nova_int id, nova_int gen, nova_int arm) {
    nvchan_catalogue_maybe_all_dead(id, gen, arm, true);
    return 0;
}

/* [221.1 №TBD, class "mutable static in a header-only runtime"]: the ONE
 * definition of every mutable file-scope variable the header-only runtime
 * used to carry as `static` — under the multi-TU split (Plan 209/297) each
 * part got its own copy, so a writer in one part and a reader in another
 * silently disagreed (os args, panic-location interning, idle-dump TLS,
 * the running coroutine). Declarations live next to their users:
 * os_env.h, effects.h, fibers.h, minicoro.h. */
nova_int _nova_argc = 0;
char**   _nova_argv = NULL;
#if defined(_WIN32)
wchar_t** _nova_wargv = NULL;
#endif

char _nova_loc_pool[NOVA_LOC_POOL_CAP][NOVA_LOC_POOL_LEN];
int  _nova_loc_pool_next = 0;

NOVA_THREAD_LOCAL struct NovaIdleDumpState* _nova_idledump_active = NULL;
NOVA_THREAD_LOCAL uv_timer_t _nova_idledump_timer;
NOVA_THREAD_LOCAL nova_bool _nova_idledump_timer_started = 0;

/* [221.1 №2375] the ONE definition of the timer observability counters
 * (channels.h): written by Nova_Time_after / the after-callbacks, read by
 * TimerMetrics.timer_* from any module. */
NovaTimerStats _nova_timer_stats = {0};
/* mco_current_co (minicoro.h) is NOT here on purpose: it lives inside
 * minicoro's MINICORO_IMPL section, and exactly one TU (fibers.c) defines
 * MINICORO_IMPL — it was never a per-part copy. */
/* Atomic flag: 0 = not initialized, 1 = init in progress, 2 = done.
 * Используем простой mutex + flag — init выполняется один раз, race window
 * минимален, дополнительный atomic не оправдан. */
static nova_mutex_t _hash_seed_mu;
static bool _hash_seed_mu_inited = false;
static bool _hash_seed_inited = false;

#if defined(_WIN32)
#  define WIN32_LEAN_AND_MEAN
#  include <windows.h>
#  include <bcrypt.h>
#  pragma comment(lib, "bcrypt.lib")
static void _nova_hash_seed_init(void) {
    uint64_t buf[2];
    NTSTATUS rc = BCryptGenRandom(NULL, (PUCHAR)buf, sizeof(buf),
                                  BCRYPT_USE_SYSTEM_PREFERRED_RNG);
    if (rc != 0) {
        fprintf(stderr, "nova: BCryptGenRandom failed для hash-seed init: 0x%lx\n",
                (unsigned long)rc);
        abort();
    }
    nova_hash_seed_k0 = buf[0];
    nova_hash_seed_k1 = buf[1];
}
#elif defined(__linux__) || defined(__APPLE__)
#  include <sys/random.h>
#  include <errno.h>
static void _nova_hash_seed_init(void) {
    uint64_t buf[2];
#if defined(__APPLE__)
    if (getentropy(buf, sizeof(buf)) != 0) {
        perror("nova: getentropy failed during hash seed initialization");
        abort();
    }
#else
    ssize_t n = getrandom(buf, sizeof(buf), 0);
    if (n != (ssize_t)sizeof(buf)) {
        fprintf(stderr, "nova: getrandom failed для hash-seed init: %s\n",
                strerror(errno));
        abort();
    }
#endif
    nova_hash_seed_k0 = buf[0];
    nova_hash_seed_k1 = buf[1];
}
#else
/* Fallback на time-based seed. Слабее (predictable если attacker знает
 * start time программы), но лучше чем zero seed. */
#  include <time.h>
static void _nova_hash_seed_init(void) {
    nova_hash_seed_k0 = (uint64_t)time(NULL) ^ 0x9E3779B97F4A7C15ULL;
    nova_hash_seed_k1 = (uint64_t)clock() ^ 0xBB67AE8584CAA73BULL;
}
#endif

/* Public lazy-init entry. Thread-safe через mutex; idempotent.
 * Hot path после init: один cmp/branch (predict-true) + early return. */
void nova_hash_seed_ensure_init(void) {
    if (_hash_seed_inited) return;
    if (!_hash_seed_mu_inited) {
        /* Init mutex inline на первом вызове. Race на самом mutex init
         * сужен до самого первого hash-вызова в программе; в single-thread
         * программе никогда не race; в multi-thread — runtime_init
         * обычно вызывается до spawn, и мы хорошо защищены. На крайний
         * случай — atomic CAS на bool. Для bootstrap: ok. */
        nova_mutex_init(&_hash_seed_mu);
        _hash_seed_mu_inited = true;
    }
    nova_mutex_lock(&_hash_seed_mu);
    if (!_hash_seed_inited) {
        _nova_hash_seed_init();
        _hash_seed_inited = true;
    }
    nova_mutex_unlock(&_hash_seed_mu);
}

/* Plan 265 Ф.3 / №553 / D454: `random_secure_u64` — CSPRNG source for
 * `real_random()` (`std/src/prelude/effects.nv`), the `#default_handler`
 * of the `Random` effect (same `real_*` family as `real_time`/`real_os`/
 * `real_fs`/`real_net`/`real_io`). Deliberately NOT built on
 * `nova_hash_seed_k0/k1` above: hash-seed is a per-process seed feeding a
 * fast non-cryptographic PRF (SipHash) — good enough to defeat
 * hash-flooding, not a promise about any SINGLE output value.
 * `real_random()` promises the opposite: every u64 is itself
 * indistinguishable from random, so every call goes to the OS CSPRNG
 * directly. Not a hot path (`Uuid.v4()`, session ids, API keys, nonces —
 * not inner-loop hashing), so the per-call syscall cost is accepted.
 *
 * Entropy-source failure: `nv_panic` (same idiom as `NOVA_INT_OVF_PANIC`,
 * `nova_rt/effects.h` — integer overflow / division by zero), matching the
 * precedent `nova_hash_seed_ensure_init` already set for THIS exact
 * failure mode ("падать лучше чем silent vulnerability", Plan 52 Ф.22) —
 * but, unlike hash-seed's `#else` branch, WITHOUT a time-based degraded
 * fallback: a weakened `real_random()` would be a silent security
 * regression, worse than a crash. See D454 for the full decision record. */
#if defined(_WIN32)
uint64_t random_secure_u64(void) {
    uint64_t v;
    NTSTATUS rc = BCryptGenRandom(NULL, (PUCHAR)&v, sizeof(v),
                                  BCRYPT_USE_SYSTEM_PREFERRED_RNG);
    if (rc != 0) {
        fprintf(stderr, "nova: BCryptGenRandom failed для Random.real_random(): 0x%lx\n",
                (unsigned long)rc);
        nv_panic(nova_str_of(  "secure random: BCryptGenRandom failed (OS CSPRNG unavailable)",
                               sizeof("secure random: BCryptGenRandom failed (OS CSPRNG unavailable)") - 1 ));
    }
    return v;
}
#elif defined(__linux__) || defined(__APPLE__)
uint64_t random_secure_u64(void) {
    uint64_t v;
#if defined(__APPLE__)
    if (getentropy(&v, sizeof(v)) != 0) {
        perror("nova: getentropy failed for Random.real_random()");
        nv_panic(nova_str_of("secure random: getentropy failed",
                             sizeof("secure random: getentropy failed") - 1));
    }
#else
    ssize_t n = getrandom(&v, sizeof(v), 0);
    if (n != (ssize_t)sizeof(v)) {
        fprintf(stderr, "nova: getrandom failed для Random.real_random(): %s\n",
                strerror(errno));
        nv_panic(nova_str_of(  "secure random: getrandom failed (OS CSPRNG unavailable)",
                               sizeof("secure random: getrandom failed (OS CSPRNG unavailable)") - 1 ));
    }
#endif
    return v;
}
#else
uint64_t random_secure_u64(void) {
    fprintf(stderr, "nova: no known OS CSPRNG source для Random.real_random() на этой платформе\n");
    nv_panic(nova_str_of(  "secure random: no OS CSPRNG source on this platform",
                           sizeof("secure random: no OS CSPRNG source on this platform") - 1 ));
    return 0; /* unreachable — nv_panic не возвращается */
}
#endif

/* ── Plan 83.1 Ф.1+Ф.2: worker-count resolution ────────────────────
 *
 * Резолвер числа worker-потоков. Порядок разрешения (Plan 83 §3 П6):
 *
 *   explicit runtime.init(n>0)  >  ENV NOVA_MAXPROCS  >  uv_available_parallelism()
 *
 * `uv_available_parallelism()` (libuv 1.52) уже cgroup+affinity-aware —
 * НЕ переизобретаем через sysconf/GetSystemInfo (это была бы регрессия
 * по cgroup-корректности в контейнерах).
 *
 * Клэмп [NOVA_MAXPROCS_MIN, NOVA_MAXPROCS_MAX]. Запрос выше потолка
 * (любой источник) → клэмп до потолка + диагностический warning на
 * stderr. Динамический re-read cgroup-квоты во время работы (Go 1.25) —
 * followup; зафиксировано как известная дельта vs Go в 06-concurrency.md. */

#define NOVA_MAXPROCS_MIN 1
#define NOVA_MAXPROCS_MAX 1024

/* Клэмпит `n` в [MIN, MAX]. При срабатывании верхнего потолка печатает
 * диагностику — `source` называет того, кто запросил завышенное число. */
static int _nova_clamp_maxprocs(int n, const char* source) {
    if (n > NOVA_MAXPROCS_MAX) {
        fprintf(stderr,
                "nova: %s requested %d workers, clamped to NOVA_MAXPROCS limit %d\n",
                source, n, NOVA_MAXPROCS_MAX);
        return NOVA_MAXPROCS_MAX;
    }
    if (n < NOVA_MAXPROCS_MIN) return NOVA_MAXPROCS_MIN;
    return n;
}

/* Парсит env-переменную NOVA_MAXPROCS. Возврат:
 *   > 0  — валидное значение (до клэмпа);
 *   0    — переменная не задана;
 *   -1   — задана, но невалидна (диагностика уже напечатана).
 * Невалидное значение НЕ abort'ит процесс — резолвер делает fallback на
 * auto-detect (Plan 83.1 Ф.2: «понятная диагностика + fallback»). */
static int _nova_parse_maxprocs_env(void) {
    const char* env = getenv("NOVA_MAXPROCS");
    if (!env || env[0] == '\0') return 0;
    errno = 0;
    char* end = NULL;
    long v = strtol(env, &end, 10);
    /* Разрешаем хвостовой whitespace, но не прочий мусор. */
    while (*end == ' ' || *end == '\t' || *end == '\r' || *end == '\n') end++;
    if (end == env || *end != '\0' || errno != 0 || v < 1 || v > INT_MAX) {
        fprintf(stderr,
                "nova: invalid NOVA_MAXPROCS=\"%s\" (expected integer >= 1); "
                "falling back to auto-detect\n", env);
        return -1;
    }
    return (int)v;
}

/* Резолвит итоговое число worker'ов из трёх источников по приоритету.
 * `explicit_n` — аргумент runtime.init (<= 0 означает «не задано явно»,
 * т.е. auto-detect). Всегда возвращает значение в [MIN, MAX]. */
int nova_runtime_resolve_maxprocs(int explicit_n) {
    /* (1) Явный аргумент runtime.init(n>0) — высший приоритет. */
    if (explicit_n > 0) {
        return _nova_clamp_maxprocs(explicit_n, "runtime.init");
    }
    /* (2) ENV NOVA_MAXPROCS. */
    int env_n = _nova_parse_maxprocs_env();
    if (env_n > 0) {
        return _nova_clamp_maxprocs(env_n, "NOVA_MAXPROCS");
    }
    /* env_n == 0 (не задано) либо -1 (невалидно — диагностика напечатана):
     * (3) авто-детект, cgroup+affinity-aware. */
    int auto_n = (int)uv_available_parallelism();
    if (auto_n < 1) auto_n = 1;
    return _nova_clamp_maxprocs(auto_n, "uv_available_parallelism");
}

/* ── Init / shutdown ──────────────────────────────────────────── */

void nova_runtime_init(int n_workers) {
    /* Idempotent guard. */
    if (!_init_mu_inited) {
        nova_mutex_init(&_init_mu);
        _init_mu_inited = true;
    }
    nova_mutex_lock(&_init_mu);
    if (_materialized) {
        /* Plan 83.1 Ф.3/Ф.4: runtime.init — одноразовый тюнер, валиден
         * только ДО первого spawn (до материализации пула). Пул уже
         * поднят → init опоздал; диагностируем громко (не молчаливый
         * no-op, маскирующий баг конфигурации), но не abort'им —
         * существующий пул корректен. */
        fprintf(stderr,
                "nova: runtime.init() ignored — M:N pool already materialized "
                "(%d workers); runtime.init is a one-shot tuner, call it "
                "before the first spawn\n", _n_workers);
        nova_mutex_unlock(&_init_mu);
        return;
    }
    /* Rule V8: an explicit runtime.init() after a completed stop is the one
     * way back — the stopped pool stays stopped for good (its fibers keep
     * their home), a new pool is armed for the next spawn. */
    if (nova_aint_load(&_pool_state) == NOVA_POOL_STOPPED)
        nova_aint_store(&_pool_state, NOVA_POOL_UNINIT);

    /* №664 (носитель №662, 2026-08-15): второй ремень SIG_IGN(SIGPIPE) для
     * программ, зовущих runtime.init() до какого-либо I/O. ГЛАВНАЯ дверь —
     * nova_driver_init (driver.c): обычный бинарь runtime.init не зовёт
     * вовсе (это явный одноразовый тюнер), что и доказал мост №662 —
     * SIG_IGN только здесь смерть 141 не снял. Полное обоснование — у
     * главной двери. */
#ifndef _WIN32
    signal(SIGPIPE, SIG_IGN);
#endif

    /* Plan 52 Ф.22: SipHash seed init upfront — готовность hash до пула. */
    nova_hash_seed_ensure_init();

    /* Plan 83.1 Ф.1+Ф.2: резолв числа worker'ов (explicit > NOVA_MAXPROCS
     * > auto-detect; клэмп [1, 1024]). Ф.4: лишь ЗАПОМИНАЕМ цель — потоки
     * поднимутся лениво на первом spawn. Повторный init до материализации
     * — валидный re-tune (последний выигрывает). */
    _target_workers = nova_runtime_resolve_maxprocs(n_workers);
    _armed = true;

    /* Plan 83.1 Ф.4: auto-shutdown. Регистрируем graceful shutdown на
     * выходе процесса — atexit покрывает нормальный return из main и
     * exit() (для _exit/abort ОС и так освобождает потоки). Один раз;
     * nova_runtime_shutdown идемпотентен (повторный вызов / явный
     * runtime.shutdown() до atexit — безопасны). */
    if (!_atexit_registered) {
        atexit(nova_runtime_shutdown);
        _atexit_registered = true;
    }
    nova_mutex_unlock(&_init_mu);
}

/* Plan 83.1 Ф.4: материализация worker-пула — собственно создание
 * worker-потоков + sysmon. Вызывается ЛЕНИВО при первом worker-bound
 * spawn (через _ensure_materialized). PRECONDITION: _init_mu удержан,
 * _armed == true, _materialized == false. Вызывается только с главного
 * потока — до материализации программа однопоточна. */
static void _materialize_pool(void) {
    int n_workers = _target_workers;
    if (n_workers < 1) n_workers = 1;  /* defensive — резолвер уже клэмпит */

    /* Plan 151 (2026-06-13): зафиксировать native-стек главного потока для
     * GC push_other_roots ДО создания worker'ов. Мы гарантированно на main
     * (см. doc выше: «до материализации программа однопоточна») и main НЕ
     * крутит fiber здесь → NT_TIB.StackBase описывает настоящий native-стек.
     * Без этого: при ≥4 worker'ах GC может сработать во время materialize'а,
     * пока main блокирован в supervised-setup и держит ЕДИНСТВЕННЫЙ корень на
     * heap-замыкание spawn-body; собственная fiber-арена main'а ещё не создана
     * (lazy на первом mco_create) → его стек выпадает из обхода → premature
     * collect замыкания → closure->fn зануляется → worker зовёт NULL (RIP=0),
     * рапортуется VEH как «fiber stack overflow in slot 0».
     * [M-cancellation-test-mono-recursion-overflow] — НЕ моно-рекурсия. */
    nova_fiber_arena_set_main_stack();

#ifdef NOVA_GC_THREADS_REGISTER
    /* Boehm требует разрешения explicit thread registration ПЕРЕД
     * первым GC_register_my_thread. Idempotent — safe вызывать
     * многократно. Without this — register fails с "Threads explicit
     * registering is not previously enabled" error. */
    GC_allow_register_threads();
#endif

    /* Plan 44.5 Layer 5: init main wake handle на nova_evloop()
     * (main thread's default loop — мы сейчас на main thread). Workers
     * зовут _wake_signal на _main_wake после fiber complete; main
     * thread в uv_run(UV_RUN_ONCE) проснётся и проверит pending_remote. */
    if (!_main_wake_inited) {
        int rc = uv_async_init(nova_evloop(), &_main_wake, _main_wake_cb);
        if (rc != 0) {
            fprintf(stderr, "nova: uv_async_init main_wake failed: %s\n",
                    uv_strerror(rc));
            abort();
        }
        /* Unref — handle не должен сам keep'ить loop alive. Loop active
         * пока есть active timer/handles из user code (sleep, channels). */
        uv_unref((uv_handle_t*)&_main_wake);
        _main_wake_inited = true;
        _nova_is_main_thread = true;  /* №1406: this IS the main thread */
        /* Plan 83.10.2: init main-loop deferred-close queue. */
        nova_close_queue_init(&_main_close_queue);
        _main_close_queue_inited = true;
        /* [M-183-net2-loop-affinity-cross-thread-op] fix: init main-loop
         * deferred-call queue. */
        nova_call_queue_init(&_main_call_queue);
        _main_call_queue_inited = true;
    }

    _workers = (NovaWorker*)calloc((size_t)n_workers, sizeof(NovaWorker));
    if (!_workers) {
        fprintf(stderr, "nova: runtime_init OOM (%d workers)\n", n_workers);
        abort();
    }
    _n_workers = n_workers;
    nova_aint_init(&_round_robin, 0);
    _sleep_door_env_init();
    nova_globrunq_init(&_nova_global_runq);  /* Plan 83-go-cmn Ф.1: overflow queue */

#ifdef NOVA_GC_BOEHM
    /* Plan 82 Ф.3 (§П3): NovaWorker-массив calloc'нут (C-heap, не GC).
     * Каждый w->scope (NovaFiberQueue) держит указатели на nova_alloc'-
     * нутые GC-массивы (fibers / fiber_ctx / fiber_effect_snapshot / …).
     * Без явного root они достижимы лишь из не-сканируемой C-heap →
     * premature collect → UAF. Один GC_add_roots на весь worker-массив
     * (НЕ per-fiber — лимит MAX_ROOT_SETS не задет). Снимается в
     * nova_runtime_shutdown перед free(_workers). Через nova_gc_add_root, не
     * напрямую: тот вход заносит диапазон и в реестр корней alloc_boehm.c,
     * который каждая сборка пушит целиком — иначе последняя страница массива
     * (pre_cancels последнего воркера) выпадает из частичной сборки. */
    nova_gc_add_root(_workers,
                     (char*)_workers + (size_t)n_workers * sizeof(NovaWorker));
#endif

    /* Plan 211 §7.3 [M-runq-init-steal-race]: расщеплено на 2 фазы (было один
     * цикл init+spawn на итерацию). Воркер i, запущенный uv_thread_create
     * в старой единой итерации, немедленно входит в _worker_main и на первой
     * же попытке steal (nova_runq_steal по всем _n_workers) мог обратиться
     * к _workers[k] для k>i — которые main-поток ещё НЕ дошёл инициализировать
     * (или инициализирует ПРЯМО СЕЙЧАС). TSan подтвердил: write nova_runq_init
     * (main) vs atomic-read nova_runq_grab (уже запущенный воркер), БЕЗ
     * синхронизирующего mutex между ними (runq.h:131↔273). Было безобидно
     * только потому, что calloc уже занулил память ДО цикла (head=0,tail=0,
     * slots=NULL совпадают с nova_runq_init'ными значениями) — везение по
     * совпадению начальных значений, не спроектированный инвариант.
     *
     * Фикс (тот же приём, что Go procresize() строит allp[] под STW ДО
     * того, как любой G встанет на новый P; Tokio строит весь Vec<Worker>
     * до thread::spawn любого из них): Фаза 1 инициализирует КАЖДЫЙ
     * _workers[i] — ни один OS-поток ещё не существует ни для одного
     * воркера, поэтому ничто не может гоняться с этими записями. Фаза 2
     * стартует OS-потоки — к этому моменту весь _workers[] полностью
     * инициализирован, поэтому pthread_create-гарантия («запись создателя
     * ДО create() видна новому потоку») покрывает ВЕСЬ массив для КАЖДОГО
     * воркера, т.к. все записи произошли строго до ПЕРВОГО создания потока.
     * Нулевая цена — тот же объём работы, просто пересортирован. */

    /* Фаза 1: инициализировать КАЖДЫЙ _workers[i]. */
    for (int i = 0; i < n_workers; i++) {
        NovaWorker* w = &_workers[i];
        w->id = i;
        nova_abool_init(&w->stop, false);
        nova_aint_init(&w->pending_count, 0);
        /* Rule V7 / V8 per-worker words (see struct NovaWorker). */
        nova_aint_init(&w->wake_token, 0);
        nova_aint_init(&w->searching, 0);
        w->idle_passes    = 0;
        w->recheck_rounds = 0;
        w->stopped        = 0;
        /* Plan 44.7: preemption state — calloc'нуто в 0, инициализируем явно.
         * Single-threaded here (before ANY worker's uv_thread_create) — no
         * race yet, but atomic for consistency with the other 3 touch-sites
         * ([M-211-preempt-flag-plain-race]). */
        __atomic_store_n(&w->preempt_flag, 0, __ATOMIC_RELAXED);
        w->current_fiber_start = 0;
        /* [221.1 #38] container-init: НЕ наследовать ambient deadline /
         * saved_active_scope арм-сайта в вечный worker-scope (см.
         * nova_scope_init_container, fibers.h). */
        nova_scope_init_container(&w->scope);
        /* Plan 83-go-cmn Ф.1: per-worker fixed ring (inline, cannot fail). */
        nova_runq_init(&w->runq);
        /* Plan 44.5 Layer 5 park/wake: pre-alloc scope arrays on main thread
         * (GC-safe) so worker fibers don't call nova_alloc during slot alloc.
         * Also pre-alloc sched_state so park arrays exist before first park. */
        nova_scope_grow(&w->scope, 64);
        (void)nova_sched_get_state(&w->scope);
        /* dispatch_ready hook wires nova_sched_wake → worker deque push. */
        w->scope.dispatch_ready = _worker_dispatch_ready;
        w->scope.dispatch_ctx   = w;
        /* wake_pending: cross-thread fiber re-queue under mutex. */
        nova_mutex_init(&w->wake_mu);
        w->wake_pending       = NULL;
        w->wake_pending_count = 0;
        w->wake_pending_cap   = 0;
        /* Plan 83.7: runnext priority slot — initially empty. */
        w->runnext            = NULL;

        int rc = uv_loop_init(&w->loop);
        if (rc != 0) {
            fprintf(stderr, "nova: uv_loop_init failed: %s\n", uv_strerror(rc));
            abort();
        }
        rc = uv_async_init(&w->loop, &w->wake_handle, _worker_async_cb);
        if (rc != 0) {
            fprintf(stderr, "nova: uv_async_init failed: %s\n", uv_strerror(rc));
            abort();
        }
        w->wake_handle.data = w;
        /* Plan 83.10.2: per-worker deferred-close queue. */
        nova_close_queue_init(&w->close_queue);
        /* [M-183-net2-loop-affinity-cross-thread-op] fix: per-worker
         * deferred-call queue. */
        nova_call_queue_init(&w->call_queue);
    }

    /* Фаза 2: только теперь стартуют OS-потоки — каждый _workers[i] уже
     * полностью инициализирован (см. комментарий выше). */
    for (int i = 0; i < n_workers; i++) {
        NovaWorker* w = &_workers[i];
        int rc = uv_thread_create(&w->thread, _worker_main, w);
        if (rc != 0) {
            fprintf(stderr, "nova: uv_thread_create failed: %s\n", uv_strerror(rc));
            abort();
        }
    }

    /* Plan 44.7: launch sysmon thread — preemption ticker. Started ПОСЛЕ
     * workers (sysmon читает _workers/_n_workers), остановлен ПЕРВЫМ в
     * shutdown (до free(_workers)). */
    nova_abool_init(&_sysmon_running, true);
    if (uv_thread_create(&_sysmon_thread, _sysmon_main, NULL) == 0) {
        _sysmon_started = true;
    } else {
        /* sysmon — best-effort: без него runtime работает, просто без
         * автоматической preemption (остаётся кооперативный yield). */
        _sysmon_started = false;
        nova_abool_store(&_sysmon_running, false);
    }

    /* Rule V8: the pool is RUNNING — one word, published under _init_mu
     * after the whole array is built and before any reader may use it. */
    nova_aint_store(&_pool_state, NOVA_POOL_RUNNING);

    _materialized = true;

    /* Plan 83.11 Ф.2: start driver thread AFTER worker pool materialization.
     * Workers must exist before driver routes wake events to them
     * (home_worker_id references _workers[]). */
    nova_driver_init();
}

/* Plan 83.1 Ф.4: гарантирует, что пул материализован. Fast-path без
 * lock'а — после материализации `_materialized` навсегда true (до
 * shutdown). Вызывается из spawn-путей; первый spawn поднимает пул. */
static void _ensure_materialized(void) {
    if (_materialized) return;
    nova_mutex_lock(&_init_mu);
    if (!_materialized && _armed) {
        _materialize_pool();
    }
    nova_mutex_unlock(&_init_mu);
}

void nova_runtime_shutdown(void) {
    if (!_init_mu_inited) return;
    /* Rule V8 (stop is a state): THE stop is the exit from main. Owner's
     * decision of 2026-12-09 -- there is no "pool stopped, program alive":
     * main returns, the runtime waits for the root area (the join of a
     * scope ends by the scope's own rules, never by the pool's state),
     * then drains the pool and exits. So `runtime.shutdown()` has no user
     * force. User code always runs in a coroutine -- the main flow, a
     * detached main, a fiber on a worker -- while this function is called
     * with no running coroutine from exactly two places, both of them the
     * exit: the epilogue of main (before the event loop is closed) and
     * the atexit registration. A call from a coroutine returns at once.
     * The one from a worker keeps its own text: it used to join the
     * caller's own thread and come back into a fiber whose worker array
     * was already freed (SIGSEGV, 5/5 at the first safepoint). */
    if (mco_running() != NULL) {
        if (_current_worker_id >= 0) {
            fprintf(stderr, "nova: runtime.shutdown() refused: called from a fiber on "
                            "worker %d; the worker pool is stopped when main returns\n",
                    _current_worker_id);
        } else if (_nova_exit_detached_leftover > 0 && _nova_orphan_atexit_exit) {
            /* Rule V5 + V8, the third road (atexit from inside a coroutine,
             * see nova_runtime_drain_orphans): the same pool state as the
             * no-coroutine leftover below -- the workers are flagged, the
             * pool is STOPPED, nothing is joined; `exit()` ends the process. */
            for (int i = 0; i < _n_workers; i++) {
                NovaWorker* w = &_workers[i];
                nova_abool_store(&w->stop, true);
                _worker_wake_send(w);
            }
            nova_aint_store(&_pool_state, NOVA_POOL_STOPPED);
        } else {
            fprintf(stderr, "nova: runtime.shutdown() has no effect: the worker pool is "
                            "stopped when main returns\n");
        }
        return;
    }
    nova_mutex_lock(&_init_mu);
    if (!_armed) {
        nova_mutex_unlock(&_init_mu);
        return;
    }
    if (!_materialized) {
        /* Plan 83.1 Ф.4: armed, но пул так и не материализован (программа
         * вызвала runtime.init, но ни разу не сделала spawn). Потоков нет
         * — join'ить нечего, просто disarm. */
        _armed = false;
        _target_workers = 0;
        nova_mutex_unlock(&_init_mu);
        return;
    }

    /* Rule V8: RUNNING → STOPPING. From this word on a spawn is refused
     * with a language-visible error; wakes are still taken (see the state
     * table at `_pool_state`). A second caller finds STOPPING/STOPPED
     * under the same `_init_mu` and has nothing to do. */
    {
        int32_t expect = NOVA_POOL_RUNNING;
        if (!nova_aint_cas(&_pool_state, &expect, NOVA_POOL_STOPPING)) {
            nova_mutex_unlock(&_init_mu);
            return;
        }
    }

    /* Rule V5 + V8: detached fibers outlived the exit grace and this
     * shutdown was reached from atexit, not from the epilogue of main (that
     * one ends the process itself). A worker may be inside the call a
     * leftover fiber is stuck in: it is not joined, and nothing of the pool
     * is closed or freed under the threads still running -- the process is
     * ending, `exit()` carries its own code. The pool is STOPPED from this
     * word on, so a spawn is still refused. */
    if (_nova_exit_detached_leftover > 0) {
        for (int i = 0; i < _n_workers; i++) {
            NovaWorker* w = &_workers[i];
            nova_abool_store(&w->stop, true);
            _worker_wake_send(w);
        }
        nova_aint_store(&_pool_state, NOVA_POOL_STOPPED);
        nova_mutex_unlock(&_init_mu);
        fprintf(stderr,
                "nova: runtime shutdown: the worker pool is not joined -- %d detached "
                "fiber(s) outlived the exit grace\n",
                _nova_exit_detached_leftover);
        return;
    }

    /* Plan 83.11 Ф.2: stop driver thread BEFORE workers join — driver
     * routes wake-events to workers; if workers gone first, driver writes
     * to dead worker handles → UAF. */
    nova_driver_shutdown();

    /* Plan 44.7: stop sysmon ПЕРВЫМ — до free(_workers), чтобы sysmon
     * не читал освобождённую память. join гарантирует тред вышел. */
    if (_sysmon_started) {
        nova_abool_store(&_sysmon_running, false);
        uv_thread_join(&_sysmon_thread);
        _sysmon_started = false;
    }

    /* Signal stop + wake workers. */
    for (int i = 0; i < _n_workers; i++) {
        NovaWorker* w = &_workers[i];
        nova_abool_store(&w->stop, true);
        _worker_wake_send(w);
    }

    /* Join. */
    for (int i = 0; i < _n_workers; i++) {
        uv_thread_join(&_workers[i].thread);
    }

    /* Rule V8 — every fiber is accounted for. A stop tail re-queues
     * nothing: a fiber that parked or yielded inside it, and an entry that
     * reached wake_pending after the tail's last look, will never run.
     * Nothing here decides what their waiters do (no shutdown norm yet —
     * mn-coding-conventions.md §16.1); the report only ends the silence. */
    {
        int abandoned = 0;
        int unclaimed = 0;
        for (int i = 0; i < _n_workers; i++) {
            abandoned += _workers[i].stop_abandoned;
            nova_mutex_lock(&_workers[i].wake_mu);
            unclaimed += _workers[i].wake_pending_count;
            nova_mutex_unlock(&_workers[i].wake_mu);
        }
        if (abandoned + unclaimed > 0) {
            fprintf(stderr,
                    "nova: runtime shutdown: %d fiber(s) never ran again: "
                    "%d parked or yielded in the stop tail, %d left in a wake queue\n",
                    abandoned + unclaimed, abandoned, unclaimed);
        }
    }

    /* Plan 82 Ф.3: worker-потоки join'нуты (мертвы) — освободить их
     * fiber-арены. Эксклюзивный момент: исполняется только main, обход
     * списка арен GC-колбэком/find_arena не конкурирует. */
#if NOVA_FIBER_ARENA_ENABLED
    nova_fiber_arena_release_retired();
#endif

    /* Cleanup. Rule V8: `stopped` is published under the worker's wake_mu —
     * the lock every publisher of its wake_pending holds from its state
     * check to its signal. A publisher that had the lock first pushes and
     * signals while the handle is still open (this loop is waiting for the
     * lock); one that comes after sees `stopped` and refuses. Nothing else
     * runs under wake_mu here: the loop below pumps uv_run, whose close
     * callbacks may wake a fiber and land in _worker_dispatch_ready — on
     * the same wake_mu. Lock order of the runtime: wake_mu is outermost,
     * never taken while a deferred queue's own lock is held. */
    for (int i = 0; i < _n_workers; i++) {
        NovaWorker* w = &_workers[i];
        nova_mutex_lock(&w->wake_mu);
        w->stopped = 1;
        nova_mutex_unlock(&w->wake_mu);
        uv_close((uv_handle_t*)&w->wake_handle, NULL);
        /* Run one more tick to process close. */
        uv_run(&w->loop, UV_RUN_NOWAIT);
        /* [M-net-close-teardown-hang] fix (2026-07-11): drain the deferred
         * close/call queues and PUMP the loop BEFORE attempting
         * uv_loop_close, not after. Root cause: the worker's own
         * while(!stop) loop normally services close_queue/call_queue via
         * _worker_async_cb on its next uv_run(NOWAIT) tick — net.c
         * TcpListener/TcpStream .close() (nova_loop_defer_close) and
         * cross-thread net-op issues (nova_loop_defer_call, Plan
         * 183/[M-183-net2-loop-affinity-cross-thread-op]) both go through
         * these queues, even for same-thread callers. If `w->stop` flips
         * (loop above) in the narrow window between a fiber enqueuing such
         * a job and the worker's next iteration, the job is left queued
         * when the worker thread exits and is joined here — nobody left to
         * service that loop. The PREVIOUS order (uv_loop_close THEN drain)
         * was too late: draining after uv_loop_close still calls
         * uv_close()/invokes the deferred fn, but nothing ever calls
         * uv_run() again for this loop afterward, so the close_cb never
         * fires — a live uv_tcp_t/uv_udp_t handle (and its OS socket fd) is
         * silently leaked, never actually closed (uv__finish_close never
         * runs). Drain + pump here instead, while the loop is still open
         * and this cleanup path is the only thread touching it (worker
         * already joined — single-threaded now, no race). Bounded ticks
         * (not an unbounded uv_loop_alive spin) — a genuinely-stuck handle
         * must not turn a leak into a shutdown hang. */
        nova_loop_drain_calls(&w->call_queue);   /* calls first — may enqueue closes */
        nova_loop_drain_closes(&w->close_queue);
        for (int tick = 0; tick < 64 && uv_loop_alive(&w->loop); tick++) {
            uv_run(&w->loop, UV_RUN_NOWAIT);
            /* A drained call can itself enqueue a follow-on close (e.g. a
             * deferred accept-issue that errors and self-closes) — service
             * those too before giving up. */
            nova_loop_drain_calls(&w->call_queue);
            nova_loop_drain_closes(&w->close_queue);
        }
        int _nv456_lc = uv_loop_close(&w->loop);
        /* Plan 83-go-cmn Ф.1: runq is inline (no heap) → nothing to destroy. */
        free(w->wake_pending);
        w->wake_pending = NULL;
        free(w->yielded);          /* Plan 44.7 yielded-FIFO */
        w->yielded = NULL;
        /* Plan 83.6: drain SpawnCtx pool — free retained ctx buffers. */
        _nova_spawn_pool_drain(w);
        /* Plan 83.10.2 / [M-183-net2-loop-affinity-cross-thread-op]: queues
         * already drained above (pre-close, so their close_cb's/fn's
         * actually get pumped) — just tear down the now-empty structures. */
        nova_close_queue_destroy(&w->close_queue);
        nova_call_queue_destroy(&w->call_queue);
    }

    /* Rule V8: the workers are joined and their loops closed — the pool is
     * STOPPED. It accepts nothing from here on. The array is RETIRED, not
     * freed: fibers parked on a worker scope keep that scope as their home
     * and can still be woken (the read of `scope->dispatch_ready` is what
     * used to hit freed memory), so the home lives until its last reader.
     * The Boehm root stays with it for the same reason (Plan 82 Ф.3: the
     * scope's arrays are GC memory behind this C-heap container). */
    {
        NovaRetiredPool* r = (NovaRetiredPool*)malloc(sizeof(NovaRetiredPool));
        if (r) {
            r->workers    = _workers;
            r->n_workers  = _n_workers;
            r->next       = _retired_pools;
            _retired_pools = r;
        } else {
            /* OOM at stop: the array is still not freed (its scopes must
             * stay readable); only the bookkeeping node is lost. */
            fprintf(stderr, "nova: runtime shutdown: OOM retiring the worker array; "
                            "it is kept alive, unaccounted\n");
        }
    }
    _workers = NULL;
    _n_workers = 0;
    _materialized = false;
    _armed = false;
    _target_workers = 0;
    nova_aint_store(&_pool_state, NOVA_POOL_STOPPED);

    nova_mutex_unlock(&_init_mu);
}

/* ── Spawn ────────────────────────────────────────────────────── */

/* Rule V8: the refusal of a spawn on a stopping / stopped pool. The error
 * is language-visible: `nv_panic` is the runtime's panic channel (the same
 * one an out-of-bounds index reports through), so the caller sees a panic
 * with this text instead of a fiber that is never run. `where` tells a
 * stop-tail caller (a fiber the drain resumed) from an ordinary one. */
static void _pool_refuse_spawn(int from_worker) {
    const char* msg =
        from_worker
            ? "spawn refused: the worker pool is stopping (called from a fiber in the stop tail)"
            : "spawn refused: the worker pool is stopping";
    fprintf(stderr, "nova: %s\n", msg);
    fflush(stderr);
    nv_panic(nova_str_of((const uint8_t*)msg, (int64_t)strlen(msg)));
}

/* The one worker-dispatch path. `counted` is 1 only for the caller that
 * owns a scope (nova_runtime_spawn_into): such a fiber joins the №656
 * population -- marked and counted here, after mco_create and before the
 * push that publishes it to a worker. */
static void spawn_global_impl(void (*entry)(mco_coro*), void* user, int counted) {
    /* Owner roots enter via nova_fiber_spawn_into only. Keep them out of
     * the worker fast path, the overflow ring and work stealing. */
    if (nova_owner_generation((NovaSpawnCtxBase*)user)) abort();
    /* Rule V8: a spawn after the stop began is refused — before the
     * auto-arm below, which would otherwise arm a fresh pool over a
     * stopped one. STOPPED is final until an explicit runtime.init(). */
    if (nova_aint_load(&_pool_state) >= NOVA_POOL_STOPPING)
        _pool_refuse_spawn(_current_worker_id >= 0);
    /* Plan 83.2 Ф.1: auto-arm на первом spawn (default-on M:N). */
    _auto_arm_if_needed();
    if (!_armed) {
        /* Plan 83.2 Ф.1 примечание: ветка теоретически достижима только
         * если _auto_arm_if_needed разпал (resolve_maxprocs OOM), что не
         * происходит на текущем коде — clamp [1,1024] всегда возвращает
         * валидное число. Оставлено как safety net на случай поломки
         * резолвера. */
        if (_nova_active_scope) {
            nova_fiber_spawn_into(_nova_active_scope, entry, user);
        } else {
            fprintf(stderr, "nova: runtime_spawn_global: not armed + no active scope\n");
            abort();
        }
        return;
    }
    /* Plan 83.1 Ф.4: первый worker-bound spawn материализует пул. */
    _ensure_materialized();

    int idx = (int)((uint32_t)nova_aint_inc(&_round_robin) % (uint32_t)_n_workers);
    NovaWorker* target = &_workers[idx];

    /* Plan 44.5 Layer 2: create mco_coro + push в target's deque.
     * nova_fiber_spawn_into push'ит в scope arrays, но мы хотим в deque.
     * Использую low-level mco_create + manual deque push. */
    mco_desc desc = _NOVA_MCO_DESC_INIT(entry);
    desc.user_data = user;
    mco_coro* co = NULL;
    mco_result r = mco_create(&co, &desc);
    if (r != MCO_SUCCESS || co == NULL) {
        fprintf(stderr, "nova: runtime_spawn_global: mco_create failed (%d)\n", (int)r);
        abort();
    }
    nova_fiber_post_create(co);  /* Plan 82 Ф.1: patch ctx.stack_limit (Windows) */
    if (counted) co->nova_first_run_pending = 1;
    /* Plan 83.11 Phase B (2026-05-28): route via wake_pending (mutex) instead
     * of direct deque push.
     *
     * Root cause of "1 fiber never starts" bug: nova_deque_push wrote `bottom`
     * (RELAXED) concurrently with the owner worker's nova_deque_pop which also
     * writes `bottom` (RELAXED). On x86 TSO the race is rare but real: if the
     * worker's `bottom = b-1` store lands AFTER main's `bottom = b+1` store, the
     * pushed item strands above `bottom` and is never popped or stolen.
     *
     * Fix: use the existing wake_pending path (mutex-protected MPSC queue),
     * the same path used by _worker_dispatch_ready cross-thread. The worker
     * drains wake_pending → deque at every iteration start, so latency is
     * unchanged (≤ 1 worker loop iteration). The mutex guarantees correct
     * visibility of ctx fields without the SEQ_CST fence hack. */
    __atomic_thread_fence(__ATOMIC_SEQ_CST);  /* visibility of ctx fields */
    /* Rule V8: the push, the state check and the signal sit under the one
     * wake_mu that shutdown holds while it closes this worker — same
     * discipline as _worker_dispatch_ready. */
    nova_mutex_lock(&target->wake_mu);
    if (target->stopped || nova_aint_load(&_pool_state) == NOVA_POOL_STOPPED) {
        nova_mutex_unlock(&target->wake_mu);
        mco_destroy(co);
        _pool_refuse_spawn(_current_worker_id >= 0);
        return;
    }
    if (target->wake_pending_count >= target->wake_pending_cap) {
        int new_cap = target->wake_pending_cap > 0 ? target->wake_pending_cap * 2 : 8;
        target->wake_pending = (mco_coro**)realloc(target->wake_pending,
                                                    (size_t)new_cap * sizeof(mco_coro*));
        if (!target->wake_pending) abort();
        target->wake_pending_cap = new_cap;
    }
    /* Counted with the push that dispatches it -- after every refusal,
     * before publication: the same fibers the mark above names. */
    if (counted) nova_diag656_count_spawn();
    target->wake_pending[target->wake_pending_count++] = co;
    nova_aint_inc(&target->pending_count);
    _worker_wake_send(target);
    _sleep_door_note_publish(target);
    nova_mutex_unlock(&target->wake_mu);
}

void nova_runtime_spawn_global(void (*entry)(mco_coro*), void* user) {
    spawn_global_impl(entry, user, 0);
}

/* Plan 44.5 Layer 5: structured M:N spawn — distribute fiber на worker
 * + tracking в parent scope. Caller (codegen) обязан set
 * ctx->_nova_parent_scope = scope **перед** этим вызовом — entry-функция
 * читает поле для post-completion decrement + signal_main.
 *
 * Release ordering на increment — main thread в supervised_run wait-loop
 * увидит инкремент до того как worker fiber sees decremented count
 * (через cause-effect через memory). */
void nova_runtime_spawn_into(struct NovaFiberQueue* scope,
                              void (*entry)(mco_coro*),
                              void* user) {
    if (!scope) {
        fprintf(stderr, "nova: runtime_spawn_into: NULL scope\n");
        abort();
    }
    /* Plan 83.4.5.7 (2026-05-23): pin SpawnCtx в parent scope's ctx_pins
     * для GC reachability. Без pin'а — ctx достижим только через worker
     * deque slot (malloc'd, не GC-scanned) → Boehm может collect/zero
     * fields ДО worker resume. Симптом: worker reads ctx->_nova_parent_scope
     * == NULL → spawn entry skip'ает preamble + epilogue → main hang в
     * supervised_run_impl wait-loop'е (pending_remote stays > 0). */
    /* Rule V8: refuse BEFORE the scope is touched — a child slot, a pin
     * and a pending_remote increment that no child will ever pay back
     * would hold the parent's join open for good. */
    if (nova_aint_load(&_pool_state) >= NOVA_POOL_STOPPING)
        _pool_refuse_spawn(_current_worker_id >= 0);
    nova_scope_pin_ctx((NovaFiberQueue*)scope, user);
    /* Plan 83.2 Ф.1: auto-arm на первом spawn (default-on M:N).
     * supervised{} использует этот путь через codegen — каждый spawn
     * внутри supervised теперь идёт через worker pool. */
    _auto_arm_if_needed();
    if (!_armed) {
        /* Safety net (см. spawn_global): теоретически недостижимо после
         * _auto_arm_if_needed. */
        nova_fiber_spawn_into((NovaFiberQueue*)scope, entry, user);
        return;
    }
    /* Plan 173.0 Ф.2 (A2.2): assign this remote child its own retention
     * slot in the parent scope's child_error[]/child_ctx[] arrays — on
     * THIS (spawning) thread, before the push, so the slot exists no later
     * than the increment below makes the child visible to the drain loop.
     * -1 sentinel (codegen init) would otherwise persist and disable Ф.2/Ф.3
     * retention for this child (nova_fiber_report_child_kinded /
     * nova_scope_retain_or_release_child both no-op on slot < 0). */
    ((NovaSpawnCtxBase*)user)->_nova_parent_slot =
        nova_scope_alloc_child_slot((NovaFiberQueue*)scope);
    /* Increment ДО push'а — main thread в drain-loop должен видеть
     * pending_remote > 0 даже если worker сразу подхватит fiber и завершит
     * его до того как main опросит counter. */
    nova_aint_inc(&((NovaFiberQueue*)scope)->pending_remote);
    /* The push goes through the worker-dispatch path; it marks and counts
     * this fiber for №656 once it is created. */
    spawn_global_impl(entry, user, 1);
}

/* Plan 44.5 Layer 5: signal main thread из worker context'а.
 * No-op до runtime.init либо после shutdown — main thread в этих режимах
 * либо вообще нет (test'у без init), либо exit'ит (shutdown).
 *
 * Plan 83.10.3 (2026-05-26): nested supervised fix does NOT require broadcasting
 * here. Workers inside pump_scope poll with UV_RUN_NOWAIT + uv_sleep(1) rather
 * than blocking on UV_RUN_ONCE, so they discover pending_remote==0 within 1ms
 * without needing an explicit wakeup signal. Broadcast reverted: it caused
 * uv_async_send storms (16 workers x many completions) that TIMEOUTed
 * plan83_6 spawn-pool tests. */
void nova_runtime_signal_main(void) {
    if (_main_wake_inited) {
        nova_wake_signal(&_main_wake);
    }
    /* 221.1 nested-scope-channel-hang: a worker that joins a nested scope
     * waits on its own loop (pump step 5), not on a poll — a fiber of that
     * scope finishing has to break that wait, or the join sees the
     * completion only when its 1 ms bound expires. */
    _poke_pumping_workers();
}

/* 221.1 №1406: poke the thread that drives a bootstrap scope after a wake.
 *
 * `nova_goready` on a scope with `dispatch_ready == NULL` only flips flags
 * (parked[slot], fiber_state) and leaves the resume to the scope's driver —
 * `nova_supervised_run_impl` / `nova_supervised_drain_main_scope` on the main
 * thread, which idles in `uv_run(nova_current_loop(), UV_RUN_ONCE)` once every
 * live fiber is parked. That wait is a real blocking syscall whenever the main
 * loop holds a referenced handle — e.g. a `TcpListener` bound on main while a
 * detached fiber sits in `accept()` — and `_main_wake` is unref'd, so nothing
 * but an event on main's OWN loop ends it. A waker on another thread (a
 * worker's `ChanTx.send` -> `Condvar.notify_one`, a mutex/semaphore release)
 * published the flags and returned: the main fiber stayed parked until the
 * next unrelated I/O event (№1406: forever, when none came). Without such a
 * handle `uv_run` returned at once and the pump merely spun — which is why the
 * hang needed a parked Net fiber to show.
 *
 * Every bootstrap scope under the armed runtime is driven by the main thread
 * (local fibers exist only in `_nova_main_scope`; orphan and nested scopes
 * route through workers, whose scopes carry `dispatch_ready`), so the poke is
 * `_main_wake`. Lost-wake-free: the caller publishes the flags BEFORE this
 * send; if the pump consumes the async before blocking, the consumption
 * happens-after the publish and its next step sees the fiber ready; if not,
 * the async stays pending and `UV_RUN_ONCE` returns at once (the same
 * argument as the №694 stop-recheck in `_worker_main`). Skipped on main
 * itself: a wake issued there comes from inside the pump, which re-steps
 * anyway. No-op before `nova_runtime_init` / in the non-armed runtime, where
 * the waker is the pump's own thread. */
void nova_runtime_poke_bootstrap_driver(void) {
    if (!_nova_is_main_thread) nova_runtime_signal_main();
}

/* 221.1 №1406: reference `_main_wake` for the duration of one blocking pump
 * wait on the main thread, so `uv_run(UV_RUN_ONCE)` polls (and sleeps) even
 * when no user handle keeps the loop alive — see `_nova_pump_wait_once`
 * (fibers.h). Returns whether a hold was taken; pair a `true` with
 * `nova_runtime_main_wake_unhold`. Both run on the main thread only, the
 * thread that owns the loop, so uv_ref/uv_unref are safe here. */
bool nova_runtime_main_wake_hold(uv_loop_t* loop) {
    if (local_owner.bell && local_owner.bell->loop == loop) {
        uv_ref((uv_handle_t*)local_owner.bell);
        return true;
    }
    if (!_nova_is_main_thread || !_main_wake_inited) return false;
    if (loop != _main_wake.loop) return false;
    uv_ref((uv_handle_t*)&_main_wake);
    return true;
}

void nova_runtime_main_wake_unhold(void) {
    if (local_owner.bell) {
        uv_unref((uv_handle_t*)local_owner.bell);
        return;
    }
    uv_unref((uv_handle_t*)&_main_wake);
}

/* Plan 83.10.3 (2026-05-26): run one fiber on worker w — extracted logic from
 * _worker_main fiber-run block. Handles context save/restore, CAS guard,
 * parked/dead/yielded post-resume transitions.
 *
 * Caller guarantees: co is MCO_SUSPENDED (or MCO_DEAD for safety check),
 * and we are on worker thread w (_current_worker_id == w->id). */
static void _worker_run_one_fiber(NovaWorker* w, mco_coro* co) {
    NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);

    __atomic_store_n(&w->preempt_flag, 0, __ATOMIC_RELAXED);  /* [M-211-preempt-flag-plain-race] */
    __atomic_store_n(&w->current_fiber_start, uv_hrtime(), __ATOMIC_RELAXED);

    /* presume-cas-gate (221.1 №446/№447): THE single resume call — see
     * _worker_main for the full rationale. This call site used to be
     * MISSING the "displaced fiber" restore branch (`_nova_worker_slot <=
     * -2`) that the main loop had — a second, narrower instance of the
     * "convention on N sites, not structure" pattern found while
     * unifying; `_nova_resume_restore_ctx_tls` (the SAME hook the main
     * loop and cleanup-drain use) now gives this call site the complete,
     * correct 3-branch restore too. `ro.owned == false` covers CAS-loser
     * AND №446 (co not SUSPENDED — duplicate pop of an already-dead co):
     * caller must not touch co further either way. */
    NovaResumeOutcome ro = nova_resume_fiber(co, base,
        _nova_resume_restore_ctx_tls, _nova_resume_save_ctx_tls);

    __atomic_store_n(&w->current_fiber_start, 0, __ATOMIC_RELAXED);

    if (!ro.owned) return;  /* другой owner, или co не был SUSPENDED: skip dispose */

    _worker_after_resume(w, co, ro, 0);
}

/* [PERMANENT REGRESSION PROBE — 221.1 №446] trivial fiber body — returns
 * immediately so the coro reaches MCO_DEAD after exactly one resume. */
static void _nova_p446_probe_entry(mco_coro* co) {
    (void)co;
}

/* [PERMANENT REGRESSION PROBE — 221.1 №446] presume-cas-gate window:
 * deterministic, timing-INDEPENDENT proof of `nova_resume_fiber`'s core
 * contract — "a duplicate resume attempt on a co that is NOT MCO_SUSPENDED
 * (already DEAD, in this probe) must return owned=false" — the exact
 * structural invariant that closes №446 (a duplicate pop of an
 * already-dead co used to default to owned=true and fall through to a
 * SECOND mco_destroy + sweep).
 *
 * KEPT PERMANENTLY (not removed post-window): does NOT depend on winning
 * the organic wake_pending-duplicate-push race (which this window's stress
 * fixture — docs/plans/repro/presume_446_stress.nv — did NOT reproduce in
 * ~180 attempts, ~2M+ fiber lifecycles — see that file's header and the
 * window's commit log for the honest result). A probability-based stress
 * test can silently stop catching a future regression if the race window
 * narrows; this probe calls the single resume function twice on the same
 * co directly — exactly the "duplicate pop" shape — and is deterministic
 * pass/fail on every single run. Doubled as the "подсунь негодное"
 * fault-injection proof: with the CAS gate deliberately reverted to the
 * pre-fix default (`out.owned = true` outside the MCO_SUSPENDED branch),
 * this probe's assertion goes red immediately (`ro2.owned=1` instead of
 * `0`) — see window report for the exact captured output.
 *
 * Returns 1 iff the CORRECT (fixed) behavior held for all three checks;
 * 0 if ANY check failed (i.e. the №446 defect is present). */
nova_int nova_p446_sabotage_probe(void) {
    static NovaSpawnCtxBase probe_ctx;
    memset(&probe_ctx, 0, sizeof(probe_ctx));

    mco_desc desc = _NOVA_MCO_DESC_INIT(_nova_p446_probe_entry);
    desc.user_data = &probe_ctx;
    mco_coro* co = NULL;
    mco_result r = mco_create(&co, &desc);
    if (r != MCO_SUCCESS || co == NULL) {
        fprintf(stderr, "nova: p446 probe fiber create failed (%d)\n", (int)r);
        abort();
    }

    /* First "pop": fresh, MCO_SUSPENDED, state IDLE (zero-init) — must WIN
     * the CAS and run the trivial entry to completion (MCO_DEAD). */
    NovaResumeOutcome ro1 = nova_resume_fiber(co, NULL, NULL, NULL);

    /* Second "pop" of the SAME co pointer — the duplicate-push shape from
     * registry №446. co is now MCO_DEAD, not MCO_SUSPENDED. The correct
     * (fixed) contract: owned=false, untouched. The pre-fix contract
     * (sabotage target): `_nova_state_owned` defaulted true here, and the
     * caller would go on to mco_destroy(co) A SECOND TIME. */
    NovaResumeOutcome ro2 = nova_resume_fiber(co, NULL, NULL, NULL);

    int ok = ro1.owned && ro1.dead && !ro2.owned;
    fprintf(stderr,
        "[p446-probe] ro1.owned=%d ro1.dead=%d ro2.owned=%d ro2.dead=%d "
        "→ %s\n",
        (int)ro1.owned, (int)ro1.dead, (int)ro2.owned, (int)ro2.dead,
        ok ? "CORRECT (№446 closed)" : "DEFECT REPRODUCED (№446 live)");
    fflush(stderr);

    mco_destroy(co);  /* the ONE legitimate destroy, done by the probe itself */
    return ok ? 1 : 0;
}

#define NOVA_CANCEL_WALK_CHUNK 64

/* ── Plan 83.10.2 (2026-05-26): nova_runtime_cancel_worker_fibers ───
 *
 * Under armed M:N, fiber preamble sets _nova_active_scope = &w->scope
 * (worker scope). Timer/channel stop_cbs are registered in &w->scope's
 * sched_state. The supervised cancel-token is bound to the supervised
 * scope. When tok.cancel() fires, nova_sched_cancel_all_pending(supervised_
 * scope) finds nothing because stop_cbs live in worker scopes.
 *
 * This function walks all worker scopes and cancels slots where the
 * fiber's _nova_parent_scope == target_scope. Stop_cb uses nova_loop_
 * defer_close (Plan 83.10.2 Ф.3) so the dispatch is always on the
 * owning loop's thread — safe for cross-thread cancel.
 *
 * Memory ordering (Plan 83.10.2 fix):
 *   pending_stop_cb is written via RELEASE store in nova_sched_register_pending.
 *   We must read it via ACQUIRE load so that if we observe a non-NULL value,
 *   we are guaranteed to also see the pending_handle write that preceded the
 *   RELEASE store. Without this, the compiler + CPU (on ARM in particular,
 *   but also theoretically on x86 with compiler reordering) could observe
 *   pending_stop_cb=NULL even after the fiber completed register_pending,
 *   causing cancel_worker_fibers to miss the fiber → permanent park → TIMEOUT.
 *   This is the root cause of the heisenbug where fprintf "fixed" the hang
 *   (fprintf's stdio lock is a full memory fence). */
void nova_runtime_cancel_worker_fibers(struct NovaFiberQueue* target_scope) {
    /* [M-187-sse-live-tls-server-hang] fix (2026-07-15): this function used to
     * return UNCONDITIONALLY once the driver started (Plan 83.11 Ф.3), on the
     * theory that "Driver's CANCEL_SCOPE job handles all sleep-related cancel
     * through single-mutator armed_sleeps_head walk. Running legacy too
     * creates double-wake race" — true for Time.sleep, but the blanket
     * early-return ALSO silently dropped cancellation for every OTHER
     * pending_stop_cb-registered park (TCP connect/read/write, TLS handshake/
     * read/write, UDP, DNS — every `nova_sched_register_pending` call site in
     * net.c) once the driver is up, which in this M:N runtime is almost
     * immediately after the FIRST spawn (`_materialize_pool` calls
     * `nova_driver_init()` right after worker-pool materialization). A
     * `supervised(deadline:)` scope whose child is genuinely mid a real
     * network op (aggregator flagship's live-TLS lanes: DNS resolve → TCP
     * connect → TLS handshake → read, `examples/flagship/aggregator/src/
     * app/live.nv`'s `live_fetch_weather`) at deadline-elapse would call
     * `nova_scope_deliver_cancel` → this fn → no-op → the fiber's async
     * handle is never closed → `pending_remote` never decrements →
     * `nova_supervised_run_impl`'s wait loop spins forever (confirmed:
     * repro'd with an artificially-tightened `LIVE_BUDGET_MS`, 100% CPU on
     * the worker thread, no watchdog dump — reached `alive==0`/`remote>0`
     * every iteration but the child fiber was never actually stuck-alive,
     * just genuinely still parked on a real, uncancelled network op).
     *
     * Root cause was the BLANKET skip, not the sleep-vs-network distinction
     * itself — `_nova_sleep_via_driver` (fibers.h) never calls
     * `nova_sched_register_pending` at all (it parks via `armed_sleeps_head`
     * + a bare `parked[slot]` flag, no stop_cb), so a registered stop_cb
     * (`cb && hdl` below) can ONLY belong to a net.c-style async op — never
     * a driver-routed sleep. Running the `cb(hdl)` branch unconditionally is
     * therefore safe in driver mode: it can never race the driver's own
     * armed_sleeps_head walk (disjoint fiber sets).
     *
     * [item 19 root 3] The bare-park fallback is NO LONGER driver-gated. The
     * original gate feared a double-wake against the driver's CANCEL_SCOPE
     * close_cb for a driver-routed sleep (also bare-parked, no stop_cb). That
     * race is structurally defused by the goready single-winner CAS (one
     * dispatch) plus the driver sleep's CLOSED-stage park_until predicate (an
     * early bare wake is absorbed — the fiber re-parks until the driver closes
     * the timer, then throws CANCEL). Gating the bare branch silently dropped
     * cancel for every sync-primitive waiter (Mutex/Condvar/ReentrantMutex
     * park with no stop_cb), so a nested supervised scope's parked children
     * were never released at pre-exit and the orphan drain hung. See the bare
     * branch below for the full rationale. */
    /* Cast from `struct NovaFiberQueue*` (forward-declared in runtime.h) to
     * `NovaFiberQueue*` (anonymous typedef from fibers.h) for sched helpers. */
    NovaFiberQueue* tscope = (NovaFiberQueue*)target_scope;
    if (!tscope || !_materialized) return;
    for (int i = 0; i < _n_workers; i++) {
        NovaWorker* w = &_workers[i];
        NovaSchedState* st = nova_sched_find_state(&w->scope);
        if (!st) continue;
        /* The slot table is read under its own lock, in chunks. The writers
         * of fibers[] -- nova_scope_alloc_slot (a slot taken or the arrays
         * grown), nova_scope_free_slot (a slot given back) -- hold slot_lock
         * for exactly those writes; this walk used to read the table bare
         * under the cancelling token's lock, which orders nothing here
         * (registry 221.1, the cancel walk against the slot table). The
         * chunk is copied and the lock released BEFORE any slot is acted
         * on: a stop callback and a wake never run under slot_lock. A
         * pointer in the copy may be gone by the time its slot is handled --
         * the fiber's memory is the GC's, and every slot action below is
         * keyed on (st, j) and on the fiber's own scope, never on the
         * slot's liveness. */
        for (int j0 = 0; ; j0 += NOVA_CANCEL_WALK_CHUNK) {
            mco_coro* cos[NOVA_CANCEL_WALK_CHUNK];
            int n;
            {
                int _sl_exp = 0;
                while (!__atomic_compare_exchange_n(
                            &w->scope.slot_lock, &_sl_exp, 1,
                            false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
                    _sl_exp = 0;
                }
                int wcount = (int)__atomic_load_n(&w->scope.count, __ATOMIC_ACQUIRE);
                int _cap = nova_sched_cap_acq(st);
                n = (wcount < _cap ? wcount : _cap) - j0;
                if (n > NOVA_CANCEL_WALK_CHUNK) n = NOVA_CANCEL_WALK_CHUNK;
                for (int k = 0; k < n; k++) cos[k] = w->scope.fibers[j0 + k];
                __atomic_store_n(&w->scope.slot_lock, 0, __ATOMIC_RELEASE);
            }
            if (n <= 0) break;
            for (int k = 0; k < n; k++) {
            int j = j0 + k;
                mco_coro* co = cos[k];
                NovaSpawnCtxBase* base = co ? (NovaSpawnCtxBase*)mco_get_user_data(co) : NULL;
                if (!co || mco_status(co) == MCO_DEAD) continue;
                if (!base || base->_nova_parent_scope != tscope) continue;
                /* ACQUIRE-load: pairs with RELEASE store in register_pending.
                 * Guarantees visibility of pending_handle when stop_cb != NULL. */
                NovaSchedStopCb cb;
                __atomic_load(nova_sched_pending_stop_cb_at(st, j), &cb, __ATOMIC_ACQUIRE);
                void* hdl = *nova_sched_pending_handle_at(st, j);  /* visible after ACQUIRE on cb */
                if (cb && hdl) {
                    /* ASYNC stop_cb: initiates cross-thread safe uv_close via
                     * nova_loop_defer_close; close_cb wakes fiber afterward. Never
                     * a driver-routed sleep (see fn header) — safe unconditionally,
                     * including driver mode. This is the actual fix: previously
                     * unreachable whenever driver_mode was true. */
                    cb(hdl);
                    /* [item 19 root 2] the ASYNC contract leaves the fiber parked
                     * until the backend close_cb wakes it — but by the time a
                     * (possibly repeated) cancel reaches this slot the backend
                     * event may ALREADY have fired and its wake been consumed or
                     * lost (repro_child_pipes live dump: write_cb completed with
                     * status 0, write_done=1, stage later CLOSED, yet the fiber
                     * stayed parked in _pp_write_ready's WAIT forever — the
                     * pending_remote of the orphan scope never reached 0 and
                     * pre-exit-drain waited endlessly). Deliver a direct wake as
                     * well: nova_sched_wake is idempotent (goready single-winner)
                     * and a SPURIOUS wake is absorbed by every park_until
                     * predicate's re-check (the documented contract) — the fiber
                     * either finds its predicate already true (this bug's shape:
                     * return immediately) or re-parks to wait for the genuine
                     * backend wake. SYNC stop_cbs wake on their own; the extra
                     * wake coalesces (R4 no-op).
                     *
                     * Rule V2 (2026-12-08): the wake is by pointer. The slot is
                     * only the address of the lookup: the genuinely parked
                     * coroutine is read from parked_co[j], and THAT pointer
                     * goes to nova_goready — never "wake whoever sits in slot
                     * j now". */
                    mco_coro** pparked = nova_sched_parked_co_at(st, j);
                    mco_coro* parked = pparked ? __atomic_load_n(pparked, __ATOMIC_ACQUIRE) : NULL;
                    if (parked) nova_goready(parked);
                } else if (j < nova_sched_cap_acq(st) && nova_sched_parked_load(st, j)) {
                    /* [item 19 root 3] Bare park (no registered stop_cb): direct
                     * wake. This reaches the sync-primitive waiters (Mutex/Condvar/
                     * ReentrantMutex lock+wait park via nova_sched_park_with_unlock
                     * with NO stop_cb) that a nested supervised scope's cancel must
                     * release at pre-exit — previously skipped in driver mode, so a
                     * nvchan.recv condvar waiter parked forever and the orphan
                     * scope's pending_remote never reached 0.
                     *
                     * The old driver-mode gate feared a double-wake against the
                     * driver's CANCEL_SCOPE close_cb for a driver-routed sleep (also
                     * bare-parked, no stop_cb). That is now structurally defused:
                     * nova_sched_wake is a single-winner CAS (goready R2/R3/R4), so
                     * a concurrent driver close_cb wake coalesces to ONE dispatch;
                     * and a driver sleep parks under nova_sched_park_until with a
                     * CLOSED-stage predicate, so an early bare wake is absorbed —
                     * the fiber re-parks until the driver genuinely closes the
                     * timer, then observes cancel_scope->cancel_requested and throws
                     * CANCEL (fibers.h _nova_sleep_via_driver post-park check). The
                     * sync waiters likewise observe cancel on resume (their own
                     * post-park nova_sync_cancel_scope check) and throw instead of
                     * re-parking. No double-dispatch, no permanent park.
                     * Rule V2: by pointer, from parked_co[j] — see above. */
                    mco_coro** pparked = nova_sched_parked_co_at(st, j);
                    mco_coro* parked = pparked ? __atomic_load_n(pparked, __ATOMIC_ACQUIRE) : NULL;
                    if (parked) nova_goready(parked);
                }
                /* else: fiber not yet parked; FIX 2b in _nova_sleep_via_libuv
             * will self-initiate close after register_pending completes. */
            }
        }
    }
}

/* Rule V4: the bound of the nested-scope pump's wait, in milliseconds
 * (nova_runtime_worker_pump_scope step 5). The wait ends at the first of:
 * this timer, an event of the worker's loop, the pool's stop. */
#define NOVA_PUMP_WAIT_MS 1

/* Plan 83.10.3 (2026-05-26): pump current worker's runnext+deque for a
 * fiber belonging to scope q. Called from nova_supervised_run_impl when
 * alive==0 && pending_remote>0 on a worker thread (nested supervised case).
 *
 * Strategy:
 *   1. Service our UV loop (timers, async callbacks) non-blockingly.
 *   2. Drain wake_pending queue (cross-thread fiber wakeups).
 *   3. Pop from runnext then deque.
 *   4a. If fiber belongs to scope q → resume inline via _worker_run_one_fiber.
 *   4b. If fiber belongs to different scope → push back + UV_RUN_NOWAIT + sleep(1);
 *       return so outer loop re-checks pending_remote.
 *   5. If deque empty → UV_RUN_NOWAIT, then a wait on this worker's own loop
 *      bounded by a 1 ms timer: a fiber dispatched here and a fiber of the
 *      pumped scope finishing elsewhere both land on wake_handle. */
static void _worker_pump_timer_cb(uv_timer_t* h) {
    (void)h;  /* the wait's bound only: its expiry makes uv_run return */
}

void nova_runtime_worker_pump_scope(struct NovaFiberQueue* scope) {
    int wid = _current_worker_id;
    if (wid < 0 || wid >= _n_workers || !_workers) return;
    NovaWorker* w = &_workers[wid];

    /* (1) Service UV loop non-blockingly (timers, deferred dispatches). */
    uv_run(&w->loop, UV_RUN_NOWAIT);

    /* (2) Drain cross-thread wake_pending list into the ring. */
    nova_mutex_lock(&w->wake_mu);
    for (int i = 0; i < w->wake_pending_count; i++) {
        nova_runq_put(&w->runq, &_nova_global_runq, w->wake_pending[i]);
    }
    w->wake_pending_count = 0;
    nova_mutex_unlock(&w->wake_mu);

    /* Rule V4 / V8: with nothing ready and the pool stopping, the pump does
     * not wait — it returns at once so the worker gets back to its own
     * loop, which is the one that observes `stop`. What a join does with
     * children that will never run again is the open norm of §16.1 (the
     * registry: the join loop outlives the stop); this only makes sure the
     * pump adds no wait of its own to that. */
    if (!w->runnext && nova_aint_load(&_pool_state) >= NOVA_POOL_STOPPING) return;
    /* A nested join can be the only scheduler on this worker. */
    mco_coro* co = _worker_pick_priority(w);
    if (!co) co = nova_runq_get(&w->runq);
    /* Plan 83.4.5.12 (2026-07-15): also drain THIS worker's yielded-FIFO —
     * cooperatively-preempted fibers (Plan 44.7 sysmon preemption / runtime.
     * yield) land here via _worker_run_one_fiber (line ~1980), which pump_scope
     * itself calls at step (4a). While the worker is blocked in this nested-
     * supervised pump it never returns to _worker_main's own drain
     * (_worker_yielded_pop, line ~890), so a yielded child of the very scope
     * being pumped would be black-holed → its pending_remote never reaches 0 →
     * permanent supervised hang ([M-187-supervised-nested-fiber-slot-race]:
     * dump shows the fiber SUSPENDED-not-parked with a non-empty yielded-FIFO).
     * Same class + same fix shape as the global-overflow consumer just below
     * (the "MUST run as a consumer here" note in _worker_main). Ordering
     * mirrors _worker_main exactly: runnext → runq → yielded → global. */
    if (!co) co = _worker_yielded_pop(w);
    /* Ф.1: also consult the global overflow queue — a nested-supervised pump
     * must not strand spilled fibers (compounds the overflow black-hole). */
    if (!co) co = nova_globrunq_get_one(&_nova_global_runq);

    if (!co) {
        /* (5) Nothing ready — service the loop once more, then wait on it.
         * The blind uv_sleep(1) that stood here ignored the worker's own wake
         * handle, so every nested join round cost a full millisecond while its
         * children had finished in microseconds (221.1
         * nested-scope-channel-hang: 28 000 rounds took 18 s on two workers).
         * Rule В7: the wait is announced (pump_waiting), re-checked by the
         * outer loop after every return, and finite.
         *
         * Rule V4 (the wait has a bound): this is the only wait of the
         * pump, and it is bounded twice — by NOVA_PUMP_WAIT_MS (a one-shot
         * timer on the worker's own loop: uv_run(UV_RUN_ONCE) returns no
         * later than its expiry, whatever is or is not pending on the
         * loop) and by the wake handle (a fiber of the scope finishing
         * elsewhere lands on it, nova_runtime_signal_main →
         * _poke_pumping_workers). The thread yields for the whole wait —
         * it blocks in poll, it does not spin — so one round of the outer
         * join loop costs at most one bounded wait and no unbounded pass
         * exists here. */
        uv_run(&w->loop, UV_RUN_NOWAIT);
        if (!w->pump_timer_inited) {
            uv_timer_init(&w->loop, &w->pump_timer);
            w->pump_timer.data = w;
            w->pump_timer_inited = 1;
        }
        uv_timer_start(&w->pump_timer, _worker_pump_timer_cb, NOVA_PUMP_WAIT_MS, 0);
        __atomic_store_n(&w->pump_waiting, 1, __ATOMIC_SEQ_CST);
        nova_aint_inc(&_pump_waiters);
        uv_run(&w->loop, UV_RUN_ONCE);
        __atomic_store_n(&w->pump_waiting, 0, __ATOMIC_SEQ_CST);
        nova_aint_fetch_sub_release(&_pump_waiters);
        uv_timer_stop(&w->pump_timer);
        return;
    }

    /* (4) [M-187-high-concurrency-connection-wedge] fix (2026-07-19): run ANY
     * popped fiber inline, WORK-CONSERVING — do NOT special-case "belongs to our
     * scope" by pushing a foreign fiber back.
     *
     * The old (4b) push-back-and-spin was a cross-worker deadlock: under a
     * connection storm (MAXPROCS≥2, MAX_INFLIGHT>2) every worker blocks inside a
     * nested supervised_run_impl pump, each holding a SIBLING scope's ready child
     * in its own deque. Because each pump only ran fibers of ITS OWN scope and
     * pushed every foreign child straight back to the same ring, no worker ever
     * ran another worker's child → no child completed → no parent's
     * pending_remote ever decremented → permanent wedge (watchdog:
     * `[supervised] count=0 pending_remote=1` + `STUCK_ALIVE_NOT_PARKED` fibers
     * with a registered net handle sitting un-run in a size>0 deque). Proven by
     * the MAXPROCS discriminator: 1 worker survives (no sibling to strand on),
     * ≥2 wedges; and this is a lost-wake/stuck-completion, NOT the SpawnCtx/GC
     * corruption closed separately by the child_error[] uncollectable fix.
     *
     * Running any ready fiber is always safe here (_worker_run_one_fiber saves +
     * restores the outer active-scope/slot TLS, identical to the own-scope path)
     * and always makes global progress: a foreign fiber's eventual park or
     * completion decrements ITS OWN parent's pending_remote, freeing that parent
     * to return from its pump — the cycle unwinds. The outer supervised_run_impl
     * re-checks OUR pending_remote after we return, exactly as before. This is
     * the same work-conserving discipline _worker_main already uses (it runs
     * whatever it pops, never scope-filtered). */
    _worker_run_one_fiber(w, co);
}

/* ── Plan 83.10.2 (2026-05-26): nova_loop_defer_close ───────────────
 *
 * Schedule a uv_close for `handle` on the thread that owns `loop`.
 * Thread-safe — may be called from any thread (e.g. cancel on main,
 * timer on worker). Enqueues the job on the matching NovaDeferredCloseQueue
 * then uv_async_send's the loop's wake handle so it drains promptly.
 *
 * Loop resolution:
 *   main loop (nova_evloop()) → _main_close_queue + _main_wake
 *   worker loop (&w->loop)   → w->close_queue + w->wake_handle
 *
 * Returns 0 on success, -1 on unrecognised loop or OOM. */
/* Rule V8: the worker whose loop is `loop` — in the running pool, or in
 * a retired (stopped) one. NULL for the main loop and for an unknown loop. */
static NovaWorker* _pool_worker_of_loop(uv_loop_t* loop) {
    for (int i = 0; i < _n_workers; i++) {
        if (&_workers[i].loop == loop) return &_workers[i];
    }
    for (NovaRetiredPool* r = _retired_pools; r; r = r->next) {
        for (int i = 0; i < r->n_workers; i++) {
            if (&r->workers[i].loop == loop) return &r->workers[i];
        }
    }
    return NULL;
}

/* Rule V8: a deferred job for a worker loop that no longer runs. Refused,
 * said and counted — never queued for a thread that will not come back. */
static int _pool_refuse_loop_job(NovaWorker* w, const char* what) {
    (void)w;
    int n = (int)nova_aint_inc(&_pool_refused_loop_jobs) + 1;
    fprintf(stderr,
            "nova: %s refused: the worker pool is stopped, nothing services "
            "that loop any more [%d refused]\n", what, n);
    fflush(stderr);
    return -1;
}

int nova_loop_defer_close(uv_loop_t* loop,
                          uv_handle_t* handle,
                          uv_close_cb close_cb) {
    if (!loop || !handle || !close_cb) return -1;

    /* Find the queue + async wake handle for this loop. */
    NovaDeferredCloseQueue* q    = NULL;
    uv_async_t*             wake = NULL;
    NovaWorker*             w    = NULL;

    if (_main_wake_inited && loop == nova_evloop()) {
        q    = &_main_close_queue;
        wake = &_main_wake;
    } else {
        w = _pool_worker_of_loop(loop);
        if (w && !w->stopped && nova_aint_load(&_pool_state) != NOVA_POOL_STOPPED) {
            q    = &w->close_queue;
            wake = &w->wake_handle;
        } else if (w) {
            return _pool_refuse_loop_job(w, "nova_loop_defer_close");
        }
    }

    if (!q || !wake) {
        /* Cooperative single-thread path: _main_wake not inited (no workers
         * spawned), but the loop IS the main event loop — uv_close is safe
         * because we are on the main thread and no cross-thread races exist. */
        if (!_main_wake_inited && loop == nova_evloop()) {
            uv_close(handle, close_cb);
            return 0;
        }
        /* Unknown loop — caller bug. Fall back to direct close as last resort
         * (best-effort; may be UB if cross-thread, but better than assert). */
        fprintf(stderr,
            "nova: nova_loop_defer_close: unknown loop %p (caller bug) "
            "— falling back to direct uv_close (may be cross-thread UB)\n",
            (void*)loop);
        uv_close(handle, close_cb);
        return -1;
    }

    /* Rule V8: for a worker loop the whole publish — the `stopped` check,
     * the enqueue, the signal — sits inside wake_mu, the lock shutdown
     * takes to publish `stopped` before it closes the wake handle: a job
     * is either refused or signalled to a loop whose handle is still open.
     * Lock order: wake_mu (outermost) then the queue's own lock. */
    if (w) nova_mutex_lock(&w->wake_mu);
    if (w && w->stopped) {
        nova_mutex_unlock(&w->wake_mu);
        return _pool_refuse_loop_job(w, "nova_loop_defer_close");
    }
    /* Enqueue the job under lock. */
    nova_mutex_lock(&q->mu);
    if (q->count >= q->cap) {
        int new_cap = q->cap > 0 ? q->cap * 2 : 8;
        NovaDeferredCloseJob* new_jobs = (NovaDeferredCloseJob*)realloc(
            q->jobs, (size_t)new_cap * sizeof(*new_jobs));
        if (!new_jobs) {
            nova_mutex_unlock(&q->mu);
            if (w) nova_mutex_unlock(&w->wake_mu);
            /* OOM — fall back to direct close (UB if cross-thread, but rare). */
            uv_close(handle, close_cb);
            return -1;
        }
        q->jobs = new_jobs;
        q->cap  = new_cap;
    }
    q->jobs[q->count].handle   = handle;
    q->jobs[q->count].close_cb = close_cb;
    q->count++;
    nova_mutex_unlock(&q->mu);
    /* Wake the loop thread so it drains the queue promptly. */
    nova_wake_signal(wake);
    if (w) nova_mutex_unlock(&w->wake_mu);
    return 0;
}

/* [M-183-net2-loop-affinity-cross-thread-op] fix: nova_loop_defer_call —
 * generic version of nova_loop_defer_close above (same loop-resolution +
 * mutex-queue + uv_async_send shape), for marshalling an arbitrary uv-op
 * ISSUE call (uv_read_start/uv_write/uv_tcp_init+uv_accept/uv_udp_send/
 * uv_udp_recv_start) onto the thread that owns the target handle's loop.
 *
 * Callers (net.c) only invoke this on a genuine cross-thread mismatch
 * (`nova_current_loop() != handle->loop`); the fast/common same-thread path
 * calls `fn(arg)` directly without going through this queue at all. */
int nova_loop_defer_call(uv_loop_t* loop, NovaDeferredCallFn fn, void* arg) {
    if (!loop || !fn) return -1;

    NovaDeferredCallQueue* q    = NULL;
    uv_async_t*            wake = NULL;
    NovaWorker*            w    = NULL;

    if (_main_wake_inited && loop == nova_evloop()) {
        q    = &_main_call_queue;
        wake = &_main_wake;
    } else {
        w = _pool_worker_of_loop(loop);
        if (w && !w->stopped && nova_aint_load(&_pool_state) != NOVA_POOL_STOPPED) {
            q    = &w->call_queue;
            wake = &w->wake_handle;
        } else if (w) {
            return _pool_refuse_loop_job(w, "nova_loop_defer_call");
        }
    }

    if (!q || !wake) {
        /* Cooperative single-thread path: no workers materialized, loop IS
         * the main loop — direct call is safe (single thread, no race). */
        if (!_main_wake_inited && loop == nova_evloop()) {
            fn(arg);
            return 0;
        }
        /* Unknown loop — caller bug. Fall back to a direct (possibly
         * cross-thread) call as last resort — logged, not silently UB. */
        fprintf(stderr,
            "nova: nova_loop_defer_call: unknown loop %p (caller bug) "
            "— falling back to direct call (may be cross-thread UB)\n",
            (void*)loop);
        fn(arg);
        return -1;
    }

    /* Rule V8, same shape as nova_loop_defer_close: wake_mu outermost,
     * `stopped` checked, the job enqueued and the signal sent inside it. */
    if (w) nova_mutex_lock(&w->wake_mu);
    if (w && w->stopped) {
        nova_mutex_unlock(&w->wake_mu);
        return _pool_refuse_loop_job(w, "nova_loop_defer_call");
    }
    nova_mutex_lock(&q->mu);
    if (q->count >= q->cap) {
        int new_cap = q->cap > 0 ? q->cap * 2 : 8;
        NovaDeferredCallJob* new_jobs = (NovaDeferredCallJob*)realloc(
            q->jobs, (size_t)new_cap * sizeof(*new_jobs));
        if (!new_jobs) {
            nova_mutex_unlock(&q->mu);
            if (w) nova_mutex_unlock(&w->wake_mu);
            /* OOM — fall back to direct call (UB if cross-thread, but rare). */
            fn(arg);
            return -1;
        }
        q->jobs = new_jobs;
        q->cap  = new_cap;
    }
    q->jobs[q->count].fn  = fn;
    q->jobs[q->count].arg = arg;
    q->count++;
    nova_mutex_unlock(&q->mu);
    nova_wake_signal(wake);
    if (w) nova_mutex_unlock(&w->wake_mu);
    return 0;
}

/* ── Plan 83.4.5.2 Ф.1: orphan fiber pool ─────────────────────────
 *
 * Global cooperative-fallback scope для `detach { body }` под bootstrap.
 * Под armed runtime orphan fibers идут directly через
 * nova_runtime_spawn_global (worker round-robin); orphan scope тогда
 * используется только для diagnostics (если worker fiber'у нужен home
 * scope reference).
 *
 * Semantics (паритет Go runtime.newproc orphan goroutines / tokio
 * tokio::spawn без JoinHandle):
 *   - Spawn возвращается мгновенно (fire-and-forget).
 *   - Body's errors → LogAndDrop (fprintf stderr, никаких re-throw'ов).
 *   - Drain on atexit обеспечивает что bootstrap-cooperative orphans
 *     отработают перед process exit.
 *   - Каллер может explicit `runtime.drain_orphans()` для test-suite
 *     sync (Go `sync.WaitGroup.Wait` analog).
 *
 * Реализация — НЕ под мьютексом в hot-path: cooperative bootstrap
 * single-thread; armed runtime обходит orphan_scope (spawn_global
 * round-robin). Только init/destroy под mutex (rare events). */
static NovaFiberQueue _nova_orphan_scope;
static bool           _nova_orphan_scope_inited = false;
static bool           _nova_orphan_atexit_registered = false;
static void nova_runtime_orphan_atexit(void);
static nova_mutex_t   _nova_orphan_mu;
static bool           _nova_orphan_mu_inited = false;

/* Lazy-init orphan scope state + register atexit drain. Idempotent.
 * Mutex-protected — может вызываться cross-thread (если armed runtime
 * вызывает spawn_orphan из worker context'а — теоретически не должен,
 * но защитимся). */
static void _orphan_scope_ensure_init(void) {
    if (!_nova_orphan_mu_inited) {
        nova_mutex_init(&_nova_orphan_mu);
        _nova_orphan_mu_inited = true;
    }
    nova_mutex_lock(&_nova_orphan_mu);
    if (!_nova_orphan_scope_inited) {
        /* Plan 22 Ф.7 nova_scope_init: heap-init lazy arrays.
         * [221.1 #38] container-init: orphan scope арм-ится лениво на первом
         * detach — тот же класс порчи, что worker-scope (стейл ambient
         * deadline навсегда в static-структуре); плюс detach семантически
         * СЕВЕРИТ deadline родителя (D349/D50). */
#ifdef NOVA_GC_BOEHM
        /* 221.1 №1486: структура статическая, а её массивы (fibers /
         * fiber_ctx / fiber_effect_snapshot / …) — из nova_alloc. Под
         * GC_set_no_dls(1) статик НЕ корень, так что массивы держала только
         * несканируемая память: первый же сбор отдавал их под новые объекты
         * (замер: 300 detach под NOVA_AUTOARM=0 — segfault 4/4). Тот же
         * образец, что у области воркера: один GC_add_roots на контейнер
         * (_workers, ниже в nova_runtime_init). Регистрируется ДО
         * инициализации — массивы выделяются по одному, и сбор между ними
         * забрал бы первый. Корень на всё время процесса: область живёт до
         * atexit-дренажа. Через nova_gc_add_root — как worker-массив выше
         * (реестр корней alloc_boehm.c). */
        nova_gc_add_root(&_nova_orphan_scope,
                         (char*)&_nova_orphan_scope + sizeof(_nova_orphan_scope));
#endif
        nova_scope_init_container(&_nova_orphan_scope);
        _nova_orphan_scope_inited = true;
    }
    if (!_nova_orphan_atexit_registered) {
        /* Drain перед exit'ом гарантирует bootstrap orphans завершат
         * body. atexit вызывается ДО уничтожения static state'а. */
        atexit(nova_runtime_orphan_atexit);
        _nova_orphan_atexit_registered = true;
    }
    nova_mutex_unlock(&_nova_orphan_mu);
}

void nova_runtime_spawn_orphan(void (*entry)(mco_coro*), void* user) {
    /* Rule V8: a detach while the pool is stopping is refused like a
     * spawn bound for that pool. After the COMPLETED stop `_armed` is
     * false and codegen never comes here (nova_runtime_is_initialized). */
    if (nova_aint_load(&_pool_state) == NOVA_POOL_STOPPING)
        _pool_refuse_spawn(_current_worker_id >= 0);
    _orphan_scope_ensure_init();
    /* Plan 83.4.5.2: armed branch → push в worker deque напрямую
     * (worker pool обрабатывает; no scope binding — fiber orphan).
     * NovaSpawnCtxBase._nova_parent_scope = NULL → entry-функция знает
     * что нет scope для pending_remote / error reporting → LogAndDrop
     * path активируется при throw'ах. */
    if (_armed) {
        /* Под armed orphan goes directly в worker pool. Caller (codegen)
         * уже set ctx->_nova_parent_scope = NULL (см. emit_detach). */
        nova_runtime_spawn_global(entry, user);
        return;
    }
    /* Bootstrap fallback: cooperative spawn в orphan scope queue. */
    nova_fiber_spawn_into(&_nova_orphan_scope, entry, user);
}

/* Plan 83.4.5.8 (2026-05-24): explicit init для orphan scope.
 * Lazy-init guard повторно использует _orphan_scope_ensure_init. */
void nova_runtime_orphan_scope_init(void) {
    _orphan_scope_ensure_init();
}

/* Plan 83.4.5.10 Ф.3 (2026-05-24): cached inline-threshold для parallel-for.
 * Race-tolerant lazy init — multiple threads converge к одному значению;
 * intermediate -1 → один extra getenv (harmless). После warm-up — lock-free
 * read одной memory location. */
long nova_runtime_parallel_inline_threshold(void) {
    static long _cached_threshold = -1;
    long v = _cached_threshold;
    if (v >= 0) return v;
    const char* env = getenv("NOVA_PARALLEL_INLINE_THRESHOLD");
    if (env && env[0] != '\0') {
        char* end = NULL;
        long parsed = strtol(env, &end, 10);
        v = (end != env && parsed >= 0) ? parsed : 32;
    } else {
        v = 32;  /* default: ~16-32 worker overhead × default 16-32 short iters */
    }
    _cached_threshold = v;
    return v;
}

/* Plan 83.4.5.8 (2026-05-24): public pointer на orphan scope.
 * Returns NULL если scope ещё не initialized. Используется codegen
 * emit_detach под armed: set ctx->_nova_parent_scope =
 * nova_runtime_orphan_scope() чтобы fiber tracking шёл через
 * pending_remote counter (как supervised children). */
struct NovaFiberQueue* nova_runtime_orphan_scope(void) {
    if (!_nova_orphan_scope_inited) return NULL;
    return (struct NovaFiberQueue*)&_nova_orphan_scope;
}

/* ─── Rule V5 + V8: the exit from main settles the detached fibers ──────
 *
 * Owner's decision of 2026-12-09: a detached fiber does not hold the
 * process. When main returns, the detached fibers still alive get the
 * exit grace to finish; those alive when it is spent get the cancel --
 * through the one entry the children of the root area know,
 * nova_scope_cancel_request; there is no second fan-out -- then a window
 * to unwind, and the process ends with a report. The order -- grace first,
 * cancel after -- is the owner's word of the same day (it replaced the
 * cancel at once, _nova_exit_detached_settle). The children of the root
 * area are waited for without a deadline, the detached fibers with one.
 *
 * The grace is a parameter of the runtime, never of an operation:
 * NOVA_EXIT_GRACE_MS, read once -- the first exit reads it, every later one
 * uses the same number. Default 1000 ms: it is the window the corpus was
 * already tuned to (the early orphan stop of [221.1 #791] fired at 1 s, and
 * the hub has to exit without a pre-exit dump inside 10 s), long enough for
 * a fiber to do its last work, short enough not to read as a hang. 0 waits
 * for nobody.
 *
 * All three roads to the exit -- the epilogue of main, the atexit
 * registration and atexit reached from inside a coroutine -- come through
 * nova_runtime_drain_orphans and this one
 * settle. What a detached fiber that outlives the grace costs: nothing is
 * freed under it (its stack, its frames and its home worker are left as
 * they are), and the workers are not joined -- a worker may be inside the
 * very call the fiber is stuck in. */
#define NOVA_EXIT_GRACE_DEFAULT_MS 1000


static uv_once_t exit_grace_once = UV_ONCE_INIT;
static int exit_grace_ms = NOVA_EXIT_GRACE_DEFAULT_MS;

static void exit_grace_init(void) {
    const char *env = getenv("NOVA_EXIT_GRACE_MS");
    if (!env || !*env) return;
    char *end = NULL;
    long parsed = strtol(env, &end, 10);
    if (*end == '\0' && parsed >= 0 && parsed <= INT_MAX / 4)
        exit_grace_ms = (int)parsed;
}

static int _nova_exit_grace_ms(void) {
    uv_once(&exit_grace_once, exit_grace_init);
    return exit_grace_ms;
}

/* Called from the epilogue of main (fibers.h, nova_supervised_drain_main_scope
 * -- its only caller is the generated main right before the orphan drain). */
void nova_runtime_main_epilogue_note(void) {
    _nova_main_epilogue = true;
}

/* The state of one fiber for the report, as a word. Read without a lock
 * from the exiting thread: the word is what the fiber's own CAS moves, so
 * every value is a state the fiber really had -- possibly a moment ago. */
static const char* _nova_exit_fiber_state(mco_coro* co) {
    if (!co) return "gone";
    if ((int)mco_status(co) == MCO_DEAD) return "done";
    switch ((int)nova_fiber_state_load(co)) {
        case NOVA_FIBER_STATE_RUNNING: return "running";
        case NOVA_FIBER_STATE_PARKED:  return "parked";
        case NOVA_FIBER_STATE_DEAD:    return "done";
        default:                       return "ready";
    }
}

/* One line per detached fiber that is still alive: those in the orphan
 * scope's own queue (the cooperative runtime), then those on a worker whose
 * scope is the orphan one, then those still in a worker's wake_pending
 * (spawned, not started yet: nova_runtime_spawn_global puts every worker-
 * bound fiber there first, and a worker shows ONE fiber in its scope at a
 * time -- measured 2026-12-09: 40 blocked detached fibers, 20 workers, 20
 * lines and "20 not attributable"). A fiber is one line: the scope slot
 * is looked through first, wake_pending lists what has no slot.
 * wake_pending is the one queue read
 * here under a lock: the worker takes from it under wake_mu, so a fiber
 * listed there is alive. The worker's run queue and its runnext slot have
 * no reading API without taking (not this file's), so their fibers are
 * counted, not read. A fiber read from a worker is a snapshot. Returns the
 * number of fibers not listed one by one. */
/* The fibers already listed by this report. A fiber preempted out of its
 * worker is re-queued through wake_pending while its slot in the worker's
 * scope stays -- measured 2026-12-09, one run in eight -- and a fiber is
 * one line. Freed before the report returns. */
static mco_coro** _nova_exit_seen = NULL;
static int       _nova_exit_seen_n = 0;
static int       _nova_exit_seen_cap = 0;

static bool _nova_exit_mark_seen(mco_coro* co) {
    for (int i = 0; i < _nova_exit_seen_n; i++)
        if (_nova_exit_seen[i] == co) return true;
    if (_nova_exit_seen_n == _nova_exit_seen_cap) {
        int cap = _nova_exit_seen_cap ? _nova_exit_seen_cap * 2 : 64;
        mco_coro** grown = (mco_coro**)realloc(_nova_exit_seen, (size_t)cap * sizeof(mco_coro*));
        if (!grown) return false;   /* not remembered: the line may repeat */
        _nova_exit_seen = grown;
        _nova_exit_seen_cap = cap;
    }
    _nova_exit_seen[_nova_exit_seen_n++] = co;
    return false;
}

static int _nova_exit_report_fibers(int remote) {
    int shown = 0;
    NovaFiberQueue* osc = &_nova_orphan_scope;
    int count = (int)nova_aint_load(&osc->count);
    for (int i = 0; i < count; i++) {
        mco_coro* co = osc->fibers ? osc->fibers[i] : NULL;
        if (!co || (int)mco_status(co) == MCO_DEAD) continue;
        if (_nova_exit_mark_seen(co)) continue;
        shown++;
        fprintf(stderr, "nova: detach-fiber %p [slot %d: %s]\n",
                (void*)co, i, _nova_exit_fiber_state(co));
    }
    int attributed = 0;
    if (_workers) {
        int n = _n_workers;
        for (int wi = 0; wi < n; wi++) {
            NovaFiberQueue* s = &_workers[wi].scope;
            int scount = (int)nova_aint_load(&s->count);
            for (int i = 0; i < scount; i++) {
                mco_coro* co = s->fibers ? s->fibers[i] : NULL;
                if (!co || (int)mco_status(co) == MCO_DEAD) continue;
                NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);
                if (!base || base->_nova_parent_scope != (NovaFiberQueue*)osc) continue;
                if (_nova_exit_mark_seen(co)) continue;
                attributed++;
                shown++;
                fprintf(stderr, "nova: detach-fiber %p [worker %d slot %d: %s]\n",
                        (void*)co, wi, i, _nova_exit_fiber_state(co));
            }
        }
        for (int wi = 0; wi < n; wi++) {
            NovaWorker* w = &_workers[wi];
            nova_mutex_lock(&w->wake_mu);
            int pending = w->wake_pending_count;
            for (int i = 0; i < pending; i++) {
                mco_coro* co = w->wake_pending ? w->wake_pending[i] : NULL;
                if (!co || (int)mco_status(co) == MCO_DEAD) continue;
                NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);
                if (!base || base->_nova_parent_scope != (NovaFiberQueue*)osc) continue;
                if (_nova_exit_mark_seen(co)) continue;
                attributed++;
                shown++;
                fprintf(stderr, "nova: detach-fiber %p [worker %d, queued to start: %s]\n",
                        (void*)co, wi, _nova_exit_fiber_state(co));
            }
            nova_mutex_unlock(&w->wake_mu);
        }
    }
    if (remote > attributed) {
        fprintf(stderr,
                "nova: detach-fiber ? [%d of them in a worker's run queue or runnext "
                "slot, not listed at the exit]\n",
                remote - attributed);
    }
    (void)shown;
    int left = remote > attributed ? remote - attributed : 0;
    free(_nova_exit_seen);
    _nova_exit_seen = NULL;
    _nova_exit_seen_n = _nova_exit_seen_cap = 0;
    return left;
}

/* The settle. Main thread, no coroutine running, the root area already
 * done. Returns the number of detached fibers that outlived the grace. */
static int _nova_exit_detached_settle(void) {
    NovaFiberQueue* osc = &_nova_orphan_scope;
    int grace_ms = _nova_exit_grace_ms();
    uint64_t begin = uv_hrtime();
    uint64_t deadline = begin + (uint64_t)grace_ms * 1000000ULL;
    /* The cancel is a flag (rule V5): this one request publishes it and
     * walks the scope once. A fiber that registers a wait after the walk is
     * reached by the next request, so the walk is repeated while the exit
     * waits -- the same periodic re-ask the orphan stop of [221.1 #791]
     * made, bounded here by the grace. With no grace the request is still
     * made: the scope is cancelled from this word on, a fiber that gets a
     * moment to run before the process ends finds the flag. The request is
     * made once something alive is seen -- an exit with every detached
     * fiber already done leaves the scope as it is. */
    /* Owner's decision of 2026-12-09 (the order, confirmed by the
     * coordinator): a detached fiber still alive at the exit is GIVEN THE
     * GRACE to finish -- no cancel is asked while the grace runs; the
     * cancel comes only once the grace is spent. Measured before, cancel
     * at once: a fiber that needed 500 ms was turned around in 26 ms and
     * printed its last line without having done the work. The price, paid
     * on purpose: a fiber parked for good costs the whole grace. */
    bool spent = false;
    int  delayed = 0;
    uint64_t last_ask = 0;
    uint64_t unwind_deadline = 0;
    for (;;) {
        int alive = nova_supervised_step(osc);
        int remote = (int)nova_aint_load(&osc->pending_remote);
        if (alive == 0 && remote == 0) break;
        uint64_t now = uv_hrtime();
        if (now >= deadline) {
            if (!spent) {
                spent = true;
                delayed = alive + remote;
                fprintf(stderr,
                        "nova: exit: %d detached fiber(s) did not finish within the exit "
                        "grace of %d ms (NOVA_EXIT_GRACE_MS); they are cancelled, the "
                        "process ends without the ones that do not unwind, the exit code "
                        "is main's own\n",
                        delayed, grace_ms);
                _nova_exit_report_fibers(remote);
                /* The cancel is a flag (rule V5): this one request
                 * publishes it and walks the scope once; a fiber that
                 * registers a wait after the walk is reached by the next
                 * request, so the walk is repeated every tick while the
                 * unwind window runs. */
                nova_scope_cancel_request(osc, NULL, NOVA_CANCEL_CAUSE_ORPHAN_STOP);
                last_ask = now;
                /* The window a cancelled fiber gets to unwind: the same
                 * number as the grace, never more than the default -- a
                 * fiber stuck in a raw call never unwinds, and it must not
                 * cost a second long wait. 0 with no grace. */
                unwind_deadline = now + (uint64_t)(grace_ms < NOVA_EXIT_GRACE_DEFAULT_MS
                                                   ? grace_ms : NOVA_EXIT_GRACE_DEFAULT_MS)
                                          * 1000000ULL;
            } else {
                if (now - last_ask >= (uint64_t)NOVA_DRAIN_TICK_NS) {
                    last_ask = now;
                    nova_scope_cancel_request(osc, NULL, NOVA_CANCEL_CAUSE_ORPHAN_STOP);
                }
                if (alive == 0 && remote == 0) return 0;
                if (now >= unwind_deadline) {
                    /* Not touched: no sweep is waited for, no state is
                     * dropped under a fiber that may still read it. */
                    return alive + remote;
                }
            }
        }
        uint64_t until = !spent ? deadline : unwind_deadline;
        if (until > now + (uint64_t)NOVA_DRAIN_TICK_NS) until = now + (uint64_t)NOVA_DRAIN_TICK_NS;
        _nova_pump_wait_once(nova_current_loop(), time_monotonic_ns() + (int64_t)(until - now));
    }
    /* Every detached fiber is done. Its worker still owes the sweep of the
     * slot ([196.6 / D466 §6 class]): waited for under the same grace, not
     * without end -- a worker held by a fiber stuck in a raw call never
     * sweeps. */
    {
        uint64_t sweep_deadline = uv_hrtime() + (uint64_t)grace_ms * 1000000ULL
                                  + 100000000ULL;
        for (;;) {
            if (nova_aint_load(&osc->pending_sweeps) <= 0) break;
            if (uv_hrtime() >= sweep_deadline) {
                int left = (int)nova_aint_load(&osc->pending_sweeps);
                fprintf(stderr,
                        "nova: exit: the worker never swept %d finished detached "
                        "fiber(s); the process ends without that sweep\n",
                        left);
                return left;
            }
            uv_run(nova_current_loop(), UV_RUN_NOWAIT);
            if (nova_aint_load(&osc->pending_sweeps) > 0) uv_sleep(1);
        }
    }
    nova_sched_drop_state(osc);
    /* [221.1 #2050] the settle delivered the scope cancel itself; the latch
     * those deliveries counted on the owner's slot must not outlive it. */
    nova_scope_release_pre_cancel(osc);
    {
        const char* atomic_err = (const char*)nova_aptr_load(&osc->first_error_atomic);
        const char* err = osc->first_error ? osc->first_error : atomic_err;
        if (err) {
            fprintf(stderr, "nova: detach-fiber error after main: %s\n", err);
        }
    }
    osc->count = 0;
    return 0;
}

void nova_runtime_drain_orphans(void) {
    /* Если scope ни разу не initialized — нечего drain'ить (programs
     * без detach'ей). */
    if (!_nova_orphan_scope_inited) return;
    /* Rule V5 + V8: the exit from main -- the epilogue and the atexit
     * registration, one road. No coroutine runs there, and nobody else will
     * ever run a detached fiber: the settle cancels, waits under the grace
     * and reports. It runs once; the second road finds it settled. */
    /* The exit reached from atexit with a coroutine running on this thread:
     * `exit()` was called from inside a fiber -- the test harness does it
     * when a test failed (emit_c.rs, `if (_nova_tests_failed > 0)
     * exit(1)`). Measured 2026-12-09 on the merged tree, before this branch
     * existed: 30,02-30,03 s and a `pre-exit-drain-10s` dump, the fiber
     * was waited for until its raw call returned (a blocked one: the 60 s
     * give-up and its code 70 instead of the harness's own 1). The same
     * settle as the two other roads: it steps the orphan scope only, the
     * coroutine that called exit() belongs to another one, and the drain
     * road below stepped that scope under a running coroutine too. The code
     * of exit() is not this thread's to know, so nothing ends the process
     * here. From a worker -- exit() called inside a detached fiber itself
     * -- the settle is not made: the owner thread is still running the
     * program; the cancel is published, and nothing is waited for. */
    if (mco_running() != NULL && _nova_orphan_atexit_exit) {
        if (_current_worker_id >= 0) {
            nova_scope_cancel_request(&_nova_orphan_scope, NULL, NOVA_CANCEL_CAUSE_ORPHAN_STOP);
            return;
        }
        if (_nova_exit_detached_settled) return;
        _nova_exit_detached_settled = true;
        _nova_exit_detached_leftover = _nova_exit_detached_settle();
        return;
    }
    if (mco_running() == NULL) {
        if (_nova_exit_detached_settled) return;
        _nova_exit_detached_settled = true;
        _nova_exit_detached_leftover = _nova_exit_detached_settle();
        if (_nova_exit_detached_leftover > 0 && _nova_main_epilogue) {
            /* In the epilogue of main the road back is unsafe with a live
             * worker: it closes the event loop the workers still signal,
             * shuts the collector down under their allocations. The process
             * ends here, with the code main was going to return (the
             * generated main returns 0 after this call). Reached from atexit
             * first -- a `exit()` of the runtime or the return of the test
             * harness -- the code is not this thread's to know: the settle
             * only records the leftover, and nova_runtime_shutdown abandons
             * the pool instead of joining it, so `exit()` carries its own
             * code to the end. */
            nova_process_exit_now(0);
        }
        return;
    }
    /* Plan 83.4.5.2 bugfix (2026-05-23): mutex НЕ держим во время drain.
     * Inner-detach из тела outer-orphan вызовет spawn_orphan →
     * _orphan_scope_ensure_init, который пытается взять тот же mutex →
     * deadlock (non-recursive POSIX mutex). Под bootstrap drain
     * single-threaded — race не существует. Под armed runtime drain
     * вызывается с main thread; workers НЕ зовут drain. Init mutex
     * нужен только для lazy-init под потенциальным cross-thread spawn,
     * не для drain. */
    /* Rule V8 (stop is a state): a detached fiber runs on the worker pool.
     * Once the pool is stopped nothing can run it — its home is a worker
     * scope, not this thread — and waiting here would be a silent hang at
     * the last fence before exit. The drain reports what is left and
     * returns; the count is the orphan scope's own pending counter (one
     * increment per detached spawn, paid back by the fiber's epilogue). */
    /* The account is settled once, by the first drain after the stop: the
     * counter is zeroed, so the drain below waits for the detached fibers
     * of the cooperative runtime only (spawned after the stop, when the
     * pool no longer exists) — those still have to run. Main thread only. */
    if (nova_aint_load(&_pool_state) == NOVA_POOL_STOPPED) {
        int left = (int)nova_aint_load(&_nova_orphan_scope.pending_remote);
        if (left > 0 && nova_aint_cas(&_nova_orphan_scope.pending_remote, &left, 0)) {
            fprintf(stderr,
                    "nova: orphan drain: the worker pool is stopped, "
                    "%d detached fiber(s) never ran again\n",
                    left);
            fflush(stderr);
        }
    }
    nova_supervised_drain_main_scope(&_nova_orphan_scope);
    /* После drain orphan scope's q->count = 0 — готов к re-use. */
}

/* The atexit registration of the orphan scope (its only one,
 * _orphan_scope_ensure_init). Sets the mark nova_runtime_drain_orphans
 * reads for its third road -- exit() from inside a coroutine -- and
 * takes it back: a drain made later by a hand of the user is not an exit. */
static void nova_runtime_orphan_atexit(void) {
    _nova_orphan_atexit_exit = true;
    nova_runtime_drain_orphans();
    _nova_orphan_atexit_exit = false;
}

/* ── Diagnostic ───────────────────────────────────────────────── */

/* Фактически поднятые worker-потоки. Plan 83.1 Ф.4: 0 до первого spawn
 * (пул ленивый), даже если runtime.init() уже вызван — для целевого
 * числа см. nova_runtime_maxprocs(). */
int nova_runtime_worker_count(void) {
    return _n_workers;
}

/* Plan 83.1 Ф.3: целевое число worker'ов (аналог Go runtime.GOMAXPROCS(-1)).
 * Отличается от worker_count(): maxprocs() — ЦЕЛЬ (резолвится и до
 * runtime.init, и после shutdown), worker_count() — фактически поднятые
 * потоки (с lazy-spawn Ф.4 это 0 пока не было первого spawn).
 *
 * Если пул поднят — возвращает реальное число. Иначе резолвит цель
 * (NOVA_MAXPROCS / auto-detect) и кэширует: target детерминирован, а
 * кэш не даёт повторно печатать clamp/invalid-диагностику на каждом
 * вызове getter'а. Race на первой инициализации кэша безвреден —
 * резолвер детерминирован, оба потока запишут одно значение. */
static int _maxprocs_cache = 0;  /* 0 = ещё не резолвилось */

int nova_runtime_maxprocs(void) {
    /* Plan 83.1 Ф.4: armed → возвращаем зафиксированную цель (потоки
     * могут быть ещё не подняты). Иначе резолвим default + кэшируем. */
    if (_armed) return _target_workers;
    if (_maxprocs_cache == 0) {
        _maxprocs_cache = nova_runtime_resolve_maxprocs(0);
    }
    return _maxprocs_cache;
}

int nova_runtime_current_worker_id(void) {
    return _current_worker_id;
}

/* Plan 83.1 Ф.4: «M:N запрошен» — runtime.init() вызван (пул может быть
 * ещё не материализован — это lazy). worker_count() == 0 до первого
 * spawn даже при is_initialized() == true. */
bool nova_runtime_is_initialized(void) {
    /* Deliberately NOT "true while STOPPED" (Rule V8, tried and taken back,
     * 2026-12-08): codegen routes a spawn / detach by this answer, and
     * `false` is the cooperative single-thread runtime — after a completed
     * runtime.shutdown() a spawn runs there, on the main thread, with no
     * pool involved. Refusing it (the direction of mn-coding-conventions
     * section 16.1) turned every spawn of the corpus CU
     * spec_tests/conformance after its test that calls runtime.shutdown()
     * into a panic. The refusal holds where the spawn is bound for the
     * pool being torn down (STOPPING: nova_runtime_spawn_into and
     * friends); what a spawn after a COMPLETED stop means is the open norm
     * of section 16.1 — the owner's decision, not this function's. */
    return _armed;
}
