#ifndef NOVA_RT_FIBERS_H
#define NOVA_RT_FIBERS_H

/* ---- Nova fiber runtime — wraps minicoro ----
 *
 * Design:
 *   spawn { body }  compiles to:
 *
 *     nova_fiber_result _r = nova_fiber_run(_nova_spawn_N, &_ctx_N);
 *
 *   where  _nova_spawn_N  is a file-scope function:
 *
 *     static void _nova_spawn_N(mco_coro* _co) {
 *         NovaSpawnCtx_N* _c = (NovaSpawnCtx_N*)mco_get_user_data(_co);
 *         nova_int _result = <body>;
 *         _c->result = _result;
 *     }
 *
 * `nova_fiber_run` creates the coroutine, resumes it to completion, then
 * returns the result stored in the ctx struct.  Because we call mco_resume
 * to completion (no yield in body), this is eager-synchronous — correct
 * semantics for Phase 5.  Cooperative yield can be added later.
 *
 * Result type: nova_int for now (most spawn bodies return int/unit).
 * The codegen stores the result as nova_int in the ctx.
 */

#include "env_read.h"
/* Pull in minicoro — define implementation in exactly one .c file. */
#ifndef MINICORO_INCLUDED_IMPL
#include "minicoro.h"
#endif

/* Plan 173.0 Ф.2: explicit (not relying on transitive minicoro.h include) —
 * used by the R2 tripwire in nova_scope_grow_children. No-op under NDEBUG
 * (release builds), matching the rest of the codebase's debug-tripwire
 * convention (canary/poison checks are debug-only). */
#include <assert.h>

#include "nova_rt.h"
/* effects.h is included by nova_rt.h before fibers.h, so NovaFailFrame
 * and _nova_fail_top are visible here. */

/* Plan 22 Ф.4 + F2 (2026-05-11): libuv MANDATORY. NOVA_USE_LIBUV должен
 * быть определён в build flags (-DNOVA_USE_LIBUV=1). No-libuv build
 * больше не поддерживается — busy-yield fallback нарушал R7 «no busy-loops»
 * и был conscious shortcut. Решение Plan 22: libuv — обязательная зависимость.
 *
 * Сборка без libuv остановится тут — `#error` указывает где fix:
 * test_runner.rs должен всегда detect_or_build_libuv и pass через build_command. */
#ifndef NOVA_USE_LIBUV
#  error "Plan 22 F2: NOVA_USE_LIBUV is mandatory. " \
          "Build chain must -DNOVA_USE_LIBUV=1 + link libuv.lib. " \
          "See test_runner.rs detect_or_build_libuv()."
#endif
#include <uv.h>
#include "eventloop.h"
#include "timer_start.h"
#include "driver.h"  /* Plan 83.11 Ф.3: NovaDriverJob, nova_driver_submit_job */

/* Plan 27 R4 → Plan 44.2 Этап 1/2: Boehm GC + minicoro fiber stacks.
 *
 * Suspended fiber stacks are off the OS stack — Boehm's conservative scanner
 * would miss pointers stored in them. GC_add_roots per-fiber hits Boehm's
 * internal root-set limit (128 entries) with many fibers.
 *
 * Solution (Plan 44.2 Этап 1):
 *  - Linux/macOS: fiber stacks allocated из per-thread mmap arena
 *    (nova_fiber_alloc). Arena registered ONE GC root для всего active
 *    range → нет MAX_ROOT_SETS issue.
 *  - Windows: пока остаётся на calloc-пути. Single-thread cooperative
 *    means GC физически не запускается между yield/resume — calloc'нутые
 *    stacks остаются «логически live» для одной collect window. Не
 *    идеально, но безопасно для bootstrap (см. Plan 42+).
 *
 * Plan 44.2 Этап 2: GC_disable/GC_enable workaround удалён — arena делает
 * его ненужным на Linux/macOS, а Windows polled только в blocking sync
 * points где fiber stacks не активны.
 *
 * Extension points (для Plan 23 concurrent GC): per-fiber root hooks
 * остаются noop'ами; concurrent collector будет полагаться на
 * arena-range root + write barriers, не на per-fiber registration. */
#ifdef NOVA_GC_BOEHM
#  include <gc.h>
#endif

static inline void _nova_gc_add_fiber_roots(mco_coro* co)    { (void)co; }
static inline void _nova_gc_remove_fiber_roots(mco_coro* co) { (void)co; }

/* Plan 44.2 Etap 1 — fiber stack arena (Linux/macOS).
 * Plan 82 Ф.1 — Windows присоединён к arena-пути.
 *
 * Wire minicoro's alloc_cb/dealloc_cb to nova_fiber_alloc/dealloc, которые
 * берут стек из per-thread арены вместо calloc. POSIX — fiber_arena.c
 * (mmap MAP_NORESERVE); Windows — fiber_arena_win.c (VirtualAlloc
 * lazy-commit). Раньше Windows шёл на minicoro default calloc (fixed
 * 56 KB, без guard, без GC-видимости fiber-стеков).
 *
 * Stack size: slot_usable (= slot_size − guard) минус минимальный
 * mco_desc header overhead. Реальный header < 1KB на amd64; 8KB
 * закладывается с запасом. */
/* Registry 221.1 No.2146: bytes of per-fiber storage every coroutine asks
 * from minicoro; the first int is the interrupt note of the fiber. */
#define NOVA_FIBER_NOTE_BYTES 64
#define _NOVA_MCO_HEADER_OVERHEAD 8192
#if (defined(__linux__) || defined(__APPLE__) || defined(_WIN32))
  #include "fiber_arena.h"
  #include "test_park_door.h"  /* Vela W1: park-core test door state (inert unless armed) */
  #if NOVA_FIBER_ARENA_ENABLED
    static inline mco_desc _nova_mco_desc_init_arena(void (*entry)(mco_coro*)) {
        /* Plan 149 (review must_fix #1/#2): derive minicoro stack_size from
         * the RUNTIME arena slot_size (env ∨ -D ∨ builtin, post round+clamp),
         * NOT the compile-time NOVA_FIBER_STACK_BUILTIN macro. nova_fiber_arena_slot_size
         * lazily inits the arena (idempotent) and returns the resolved size, so
         * minicoro's coro_size (== the `size` later requested from
         * nova_fiber_alloc) scales with the slot. This makes NOVA_FIBER_STACK
         * env actually change the usable stack (AC2) and keeps the 256KB floor
         * usable (coro_size ≤ slot_usable ⇒ nova_fiber_alloc's `size > usable`
         * guard passes). */
        size_t slot_usable = nova_fiber_arena_slot_size() - NOVA_FIBER_GUARD_SIZE;
        size_t stack_size  = slot_usable - _NOVA_MCO_HEADER_OVERHEAD;
        mco_desc d = mco_desc_init(entry, stack_size);
    /* Registry 221.1 No.2146: the fiber's own bytes -- the interrupt note
     * lives there (nova_sched.h). Fits the 8 KiB header overhead above. */
    d.storage_size = NOVA_FIBER_NOTE_BYTES;
        d.alloc_cb       = nova_fiber_alloc;
        d.dealloc_cb     = nova_fiber_dealloc;
        d.allocator_data = NULL;
        return d;
    }
    #define _NOVA_MCO_DESC_INIT(entry) (_nova_mco_desc_init_arena(entry))
  #else
    #define _NOVA_MCO_DESC_INIT(entry) (mco_desc_init((entry), NOVA_FIBER_NOTE_BYTES))
  #endif
#else
  #define _NOVA_MCO_DESC_INIT(entry) (mco_desc_init((entry), NOVA_FIBER_NOTE_BYTES))
#endif

/* Plan 82 Ф.1: post-create hook. Вызывается после КАЖДОГО mco_create.
 * На Windows патчит ctx.stack_limit корутины на committed-low слота
 * arena — обязательно для lazy-commit (иначе __chkstk-код с кадром
 * >1 страницы крашит на MSVC; Ф.0 test a, decision-point). No-op на
 * POSIX и при отключённой arena. Определена в fibers.c — нужен доступ
 * к minicoro-внутреннему типу _mco_context (виден только в TU с
 * MINICORO_IMPL). */
void nova_fiber_post_create(mco_coro* co);

/* Run a fiber to completion and return its result.
 * entry      : the generated spawn wrapper function
 * user       : pointer to a NovaSpawnCtx_N stack struct (captures)
 * out_result : pointer to a nova_int that receives the result
 */
static inline void nova_fiber_run(void (*entry)(mco_coro*), void* user) {
    mco_desc desc = _NOVA_MCO_DESC_INIT(entry);
    desc.user_data = user;
    mco_coro* co = NULL;
    mco_result r = mco_create(&co, &desc);
    if (r != MCO_SUCCESS || co == NULL) {
        fprintf(stderr, "nova: fiber create failed (%d)\n", (int)r);
        abort();
    }
    nova_fiber_post_create(co);  /* Plan 82 Ф.1: patch ctx.stack_limit (Windows) */
    _nova_gc_add_fiber_roots(co);
    /* Plan 83.4.5.7: no CAS guard здесь — nova_fiber_run is one-shot,
     * single thread, no concurrent resume race. State machine helpers
     * defined ниже после NovaSpawnCtxBase (forward-order). */
    r = mco_resume(co);
    if (r != MCO_SUCCESS) {
        fprintf(stderr, "nova: fiber resume failed (%d)\n", (int)r);
        abort();
    }
    _nova_gc_remove_fiber_roots(co);
    mco_destroy(co);
    /* result is already stored in user->result by the entry function */
}

/* nova_fiber_yield is defined later (after NovaFiberQueue / _nova_active_scope). */
static inline void nova_fiber_yield(void);

/* ---- Supervised scope: round-robin scheduler over a local fiber queue ----
 *
 * Inside a `supervised { ... }` scope, each `spawn` adds a coroutine to a
 * local NovaFiberQueue without resuming it. When the scope closes, we run
 * round-robin: keep resuming live coroutines until all are MCO_DEAD.
 * This gives real interleaving when fibers yield via nova_fiber_yield()
 * (e.g. through Time.sleep handler).
 *
 * Plan 22 Ф.7 production: NovaFiberQueue arrays — **heap-allocated**
 * через nova_alloc + capacity-doubling. Hard cap НЕТ — управляется
 * только доступной памятью managed heap.
 *
 * Memory cost:
 *  - Idle scope (count=0): ~100 bytes (struct fields, pointers NULL).
 *  - Initial alloc (на первом spawn_into): capacity=16, ~700 bytes.
 *  - Growth doubling до текущего count. На 10000 fiber'ов ~450 KB
 *    в managed heap (GC соберёт при scope-exit либо unreachable).
 *
 * NovaFiberQueue stack-footprint: ~100 bytes. Nested supervised на 50
 * уровней (нереалистично) — 5 KB stack. Старый embedded arrays был
 * ~50 KB/scope — nested overflow'ил stack на 5+ уровнях. */

#define NOVA_SCOPE_INITIAL_CAP 16

/* ─── Plan 173.0 Ф.2: per-child error retention (runtime substrate) ───
 *
 * Replaces the one-slot `first_error_atomic` CAS (which collapses N
 * simultaneous remote-child failures into a single winner — decisions 1/2
 * of docs/plans/173.0-concurrency-runtime-substrate.md) with a genuine
 * per-child slot: each M:N remote child is assigned its own index
 * (`_nova_parent_slot`, NovaSpawnCtxBase) at spawn time; on throw, that
 * child writes ONLY its own slot — no CAS, no collapsing, N failures stay
 * N distinct retained records.
 *
 * Deliberately a SEPARATE index space from the local-scheduling arrays
 * (`fibers[]`/`fiber_error[]`/`count`, Ф.1 — frozen, not touched here):
 * those stay dedicated to the bootstrap/single-thread path. Under the
 * shipped auto-arm design (codegen's `emit_main_function` calls
 * `_auto_arm_if_needed()` as main()'s first statement) the M:N remote path
 * is live before any user `spawn` executes, so a single scope object never
 * sees BOTH local- and remote-scheduled children in practice — the two
 * index spaces never collide within one NovaFiberQueue instance.
 *
 * R2 tripwire (§EXEC risk R2): capacity is frozen once the drain loop
 * starts (`_drain_started`) — every remote child is spawned into the scope
 * on the calling thread BEFORE `nova_supervised_run_impl`'s loop begins
 * (codegen emits all `spawn` statements before the scope-exit drain call,
 * and a spawned child's body has no reference to the parent's stack-local
 * NovaFiberQueue, so it cannot itself spawn further children into it) —
 * so grow-during-drain is structurally unreachable; the assert in
 * `nova_scope_grow_children` proves it stays that way. */
typedef struct {
    size_t size; /* byte length plus one; zero for a genuine C string */
    uintptr_t identity; /* source address for equality only */
} NovaFiberErrorMeta;

static inline NovaFiberErrorMeta nova_fiber_error_meta(nova_str message) {
    NovaFiberErrorMeta meta = {(size_t)message.len + 1, (uintptr_t)message.ptr};
    return meta;
}

static inline NovaFiberErrorMeta nova_fiber_c_error_meta(void) {
    NovaFiberErrorMeta meta = {0, 0};
    return meta;
}

typedef struct {
    const char*   msg;      /* NULL = empty slot (no error recorded yet) */
    NovaThrowKind kind;      /* USER / CANCEL / USER_TYPED */
    void*         reason;    /* boxed T for CANCEL (GC-managed) */
    void*         payload;   /* boxed T for USER_TYPED (GC-managed) */
    NovaTypeId    tid;       /* payload type id for USER_TYPED */
    /* Plan 173.2 (supervision-as-effect): mid-drain publication flag.
     * The writer (the failing child, worker thread) fills the fields above
     * and THEN release-stores `published=true`; the reader (the scope's
     * drive thread, nova_supervised_process_decisions) acquire-loads it
     * before touching the plain fields — a per-slot happens-before that
     * makes DURING-drain reads sound (the 173.0 end-of-drain read relied on
     * the pending_remote==0 acquire gate instead; that gate still holds for
     * the final catch-up pass). Slots have disjoint owners (one child each,
     * nova_scope_alloc_child_slot) so there is no writer-writer race. */
    nova_atomic_bool published;
    /* Plan 173.2: drive-thread-only bookkeeping — this failure has been fed
     * to the Supervisor decision exactly once. Never touched by workers. */
    nova_bool     decided;
    /* Plan 173 хвост (D414 §1, MultiError-агрегация, 2026-07-13):
     * drive-thread-only — решение по этому падению было ESCALATE (ошибка
     * участвует в primary-выборе и, если не выиграла, уходит в suppressed-
     * карман при scope re-throw). Stop-решённые остаются retained, но в
     * suppressed НЕ попадают (хендлер осознанно их выкинул — D416).
     * Для default-scope (нет супервизора) флаг не используется: там ВСЕ
     * retained не-CANCEL падения escalate-класса по определению. */
    nova_bool     escalated;
    /* 173.4 Ф.2(в): ЦЕПОЧКА ПОДАВЛЕННЫХ ОШИБОК РЕБЁНКА (D158). Без неё
     * `suppressed()` в руке супервизора возвращал пусто даже когда cleanup
     * ребёнка заведомо бросал (измерено 2026-08-15): карман наполняется при
     * ЛОВЛЕ, а рука — не ловля. Пишется ПОД ЗАМКОМ и СТРОГО ДО
     * release-стора `published` — тогда едет по существующему happens-before. */
    NovaErrorChain* suppressed;
    NovaFiberErrorMeta message;
} NovaChildError;

/* ─── Plan 175 (owner TODO closure, 2026-07-10): virtual-clock auto-idle-
 * advance for mock `Time` handlers (`std/testing/handlers.nv` mut_clock) ───
 *
 * Problem: under `with Time = mut_clock(...)`, `sleep(ms)` used to just
 * synchronously add `ms` to the mock's `current_ms` and return — no fiber
 * suspension at all. Fine for a single sequential flow, but breaks deadline
 * ORDERING across concurrently `spawn`ed fibers: since nothing ever yields
 * inside a mock sleep, whichever fiber the scheduler happens to resume
 * first runs its ENTIRE body (including the "sleep") to completion before
 * any sibling gets a turn — side effects land in spawn order, not virtual-
 * deadline order (tokio/Kotlin `TestCoroutineScheduler` parity requires
 * deadline order: a fiber sleeping 10ms should observably go before one
 * sleeping 100ms, even though neither actually waits in real time).
 *
 * Fix: `mut_clock`'s `sleep` op now computes the absolute deadline itself
 * (`current_ms + delta`) and calls the new `vclock.park_until(deadline)`
 * runtime hook BEFORE bumping `current_ms`. `park_until` parks the calling
 * fiber (if any — see `nova_vclock_park_until` below) in this per-scope
 * registry; once EVERY alive fiber of the scope is registered here (idle —
 * nobody has real work left to do), the entry with the smallest deadline
 * is fired (woken); the woken fiber resumes, bumps its OWN `current_ms` to
 * its deadline (monotonic — Nova-side, `std/testing/handlers.nv`) and
 * returns.
 *
 * Deliberately NOT reusing `nova_sched_park`/`nova_sched_wake` (the real-
 * timer/driver-facing primitive, with its own atomics and hard-won race
 * fixes documented all over this file) — virtual-clock coordination is
 * single-threaded BY CONTRACT (docs/guide/time.md "M:N-контракт": mut_clock
 * already needs `NOVA_MAXPROCS=1`, which is `nova test`'s default —
 * vela_runq.h:67 "ALL of them land on a single [worker thread]"). A separate,
 * deliberately-simple, non-atomic registry avoids any risk to the real
 * scheduler's carefully-tuned park/wake invariants. Plain `nova_fiber_
 * yield()` (not `nova_sched_park`) is used to cooperatively hand control
 * back — `nova_supervised_step` already re-resumes any slot that isn't
 * `nova_sched_park`ed on every pass, so a virtual-sleeping fiber is simply
 * resumed, spins its loop once (checking whether it's been fired yet),
 * and yields again — no busy CPU loop across passes, bounded spins.
 *
 * Real-clock path (no `with Time = mut_clock(...)` in scope) is entirely
 * untouched — mut_clock's `sleep` op is the ONLY caller of `park_until`. */
typedef struct {
    int64_t   deadline_ms;  /* absolute virtual-clock deadline (mut_clock's
                             * own `current_ms` domain — see std/testing/
                             * handlers.nv, computed by the CALLER). */
    mco_coro* co;           /* informational only (debugging); not used for
                             * dispatch — `park_until` re-checks its OWN
                             * `idx`, not `co`. */
    nova_bool fired;        /* set by whichever fiber calls fire_earliest()
                             * and finds this the (a) minimum deadline. */
    nova_bool used;         /* false = free/consumed slot. */
} NovaVClockEntry;

/* gcc 14+ (incl. 15.2, -Wincompatible-pointer-types promoted to error-by-default
 * for C) treats a tagged forward declaration (`struct NovaFiberQueue;`, as used
 * by driver.h) and an anonymous-struct typedef (`typedef struct {...} X;`) as
 * two DIFFERENT C types, even though the typedef name matches — clang accepts
 * this pattern silently. Tagging the struct here unifies both spellings into
 * one type; purely a source-level fix, no ABI/layout change. */
typedef struct NovaFiberQueue {
    /* Plan 22 Ф.7: dynamic arrays через managed heap.
     * NULL до первого spawn_into. capacity показывает alloc'нутую
     * длину массивов (все 7 синхронизированы — растут вместе). */
    mco_coro**      fibers;              /* dynamic [count] */
    void**          fiber_ctx;           /* dynamic [count] — GC root для SpawnCtx */
    NovaFailFrame** fiber_fail_top;      /* dynamic [count] */
    NovaInterruptFrame** fiber_interrupt_top; /* dynamic [count] */
    /* Registry 221.1 №1988 (class): fiber-scoped handler context that used to
     * live only in TLS and was NOT restored on resume. Both are pointers into
     * the fiber's own stack (with-block frames), so saving/restoring the value
     * is enough — the stack travels with the fiber. */
    NovaInterruptFrame** fiber_handler_iframe;  /* dynamic [count] */
    NovaFinalizerStack** fiber_finalizer_stack; /* dynamic [count] */
    NovaEffectSnapshot** fiber_effect_snapshot; /* dynamic [count] */
    /* Plan 201 trace-per-fiber (2026-07-13): per-fiber owned bucket for
     * `_nova_last_error`/`_nova_throw_site`/`_nova_throw_trace` (effects.h
     * NovaFiberErrorState). Allocated once when the slot is created
     * (nova_scope_alloc_slot / nova_fiber_spawn_into) — mirrors
     * fiber_effect_snapshot's lifecycle exactly, but swapped by POINTER
     * (not copied) around mco_resume: see effects.h NovaFiberErrorState
     * doc-comment for why a copy is unnecessary here. */
    NovaFiberErrorState** fiber_error_state;    /* dynamic [count] */
    const char**    fiber_error;         /* dynamic [count] */
    nova_bool**     fiber_did_throw;     /* dynamic [count] */
    int             capacity;            /* alloc'нутая длина массивов */
    int             count;
    /* Scope error: first error captured from any fiber. Reset on init.
     * Plan 49 Ф.2: kind + reason добавлены — supervised_run (Ф.3) различает
     * USER (re-throw) от CANCEL (silent return). USER-precedence: реальная
     * ошибка может overwrite предыдущую CANCEL (см. nova_fiber_report_error). */
    const char*     first_error;
    NovaFiberErrorMeta first_error_message;
    NovaThrowKind   first_error_kind;     /* USER (default) или CANCEL */
    void*           first_error_reason;   /* box'нутый T для CANCEL, NULL для USER */
    void*           first_error_payload;
    NovaTypeId      first_error_tid;
    /* №445 / D462 (2026-08-15): СНИМОК ДИАГНОСТИКИ ПЕРВОЙ ОШИБКИ.
     * throw-site и `?`-propagation-trace живут в per-fiber бакете
     * (Plan 201, NovaFiberErrorState), а переброс наружу происходит
     * на ДРУГОМ потоке с другим бакетом — без этого снимка
     * терминальный дамп печатал панику без `at file:line` и без
     * трассы (измерено 2026-08-15; держало красной паник-дорожку).
     * Снимается там же и по тем же правилам приоритета, что и
     * `first_error`, восстанавливается перед `nova_rethrow_scope`. */
    NovaThrowSite  first_error_site;
    NovaThrowTrace first_error_trace;
    /* 173.4 Ф.2(а): ЦЕПОЧКА ПОДАВЛЕННЫХ (D158 model B) — туда же и по той же
     * причине, что site/trace выше: узлы цепочки собраны на умирающем
     * файбере, а переброс наружу идёт на другом потоке. Без снимка
     * запись отказа печатала `suppressed:[]` даже когда cleanup заведомо
     * бросал (измерено 2026-08-15). */
    NovaErrorChain* first_error_suppressed;
    /* Cancellation: set to true after the first fiber throws.
     * Other fibers see this on their next yield-point and throw "cancelled"
     * (cooperative cancellation — D50).
     * Plan 49 Ф.2: cancel_reason_ptr — причина из bound token'а, копируется
     * при cancel(). Используется nova_fiber_yield для throw'а CANCEL+reason.
     *
     * Plan 83.4.3/B5 (2026-05-23): nova_atomic_bool — под M:N main thread
     * (token.cancel()) пишет, worker fiber'ы читают на каждом yield. На x86
     * byte-load атомарен; на ARM нужны acquire/release fences для visibility.
     * ACQUIRE-load в nova_abool_load + RELEASE-store в nova_abool_store
     * гарантирует happens-before между cancel() и yield-check на любой
     * memory-модели. Аналог tokio CancellationToken atomic-flag. */
    nova_atomic_bool cancel_requested;
    void*           cancel_reason_ptr;    /* box'нутый T (TLV-owned), NULL если без причины */
    /* Pending interrupt: when a fiber's handler-method calls `interrupt v`
     * but the matching with-frame lives on main-stack (not in fiber), we
     * cannot longjmp across the mco boundary. Instead we record the
     * interrupt value here and abort the fiber via fail-frame. After
     * supervised_run drains all fibers, on main-flow it re-issues
     * `nova_interrupt(pending_interrupt_value)` so the with-frame catches
     * it correctly. interrupt_pending=true → value is set.
     *
     * Plan 39 Issue A: добавлено `interrupt_value_ptr` для pointer/struct
     * interrupt values (parallel slot к interrupt_value). Использует ту
     * же логику pending → re-issue на main-flow. Codegen выбирает слот
     * по типу. interrupt_via_ptr=true → re-issue через nova_interrupt_ptr. */
    nova_bool       interrupt_pending;
    nova_bool       interrupt_via_ptr;     /* true: use value_ptr, иначе value */
    nova_int        interrupt_value;
    void*           interrupt_value_ptr;
    /* Plan 22 Ф.3 (D93) production: lazy-allocated park/wake state.
     *
     * Pointer-в-struct вместо global side-table (предыдущая итерация
     * Ф.3). Преимущества:
     *  - O(1) lookup (pointer-deref), не O(N) linear search.
     *  - Нет hard cap на nested scopes — managed heap unlimited.
     *  - Память выделяется только когда реально park'аем (обычно NULL).
     *  - GC автоматически освобождает state когда scope unreachable.
     *
     * NULL = ни один fiber в этом scope не park'ился (типичный случай
     * для большинства supervised блоков без Time.sleep/Channel.recv).
     * Lazy-alloc через nova_alloc при первом nova_sched_park либо
     * nova_sched_register_pending. */
    struct NovaSchedState* sched_state;
    /* Plan 44.5 Layer 5: counter fiber'ов running на workers (M:N).
     *
     * Под `runtime.is_initialized()` codegen эмитит
     * `nova_runtime_spawn_into(&scope, ...)` вместо `nova_fiber_spawn_into`.
     * spawn_into push'ит fiber в worker's deque, increments
     * `pending_remote`. После завершения worker fiber decrement'ит
     * counter + `uv_async_send` main thread wake'ом.
     *
     * `nova_supervised_run` / `drain_main_scope` ждут пока
     * `pending_remote == 0 && local fibers == 0`.
     *
     * Atomic operations:
     *   - increment: nova_aint_inc (release ordering)
     *   - decrement: nova_aint_dec (acq_rel)
     *   - load: nova_aint_load (acquire)
     *
     * Initial value 0 — для single-thread (без runtime.init) остаётся 0
     * navсегда, behaviour identical. */
    nova_atomic_int pending_remote;
    /* [196.6 / D466 §6 class, 2026-07-13] pending_sweeps — count of remote
     * children whose fiber body (epilogue) has finished but whose WORKER-side
     * post-mortem sweep (_worker_main: mco_destroy → nova_scope_retain_or_
     * release_child → nova_spawn_pool_release) has not completed yet.
     *
     * Race this closes (VEH-localized, docs/plans/196.6-race-state-dump-notes.md):
     * the child epilogue decrements `pending_remote` INSIDE the fiber; the
     * worker's sweep runs strictly AFTER the fiber returns, and
     * nova_scope_retain_or_release_child dereferences
     * `dead_ctx->_nova_parent_scope` — but by then the scope owner may have
     * observed pending_remote==0, returned from nova_supervised_run_impl, and
     * the STACK-allocated NovaFiberQueue is gone: the sweep reads (and on the
     * error-retention path WRITES child_ctx[slot] into) reused stack memory →
     * the Plan 198 floating corruption / 0xC0000005 at
     * `parent->child_capacity` (offset 0x74 off a NULL/garbage reload).
     * Same class as §12.31 `pending_driver_jobs` (stack scope must outlive
     * all async references — D466 §6); same counter-based-wait fix:
     *   - increment: child epilogue (codegen), program-order BEFORE its
     *     pending_remote release-decrement — the acquire that sees
     *     pending_remote==0 therefore also sees pending_sweeps>0 until the
     *     sweep finishes (relaxed inc suffices).
     *   - decrement: worker sweep, fetch_sub RELEASE, AFTER retain/release —
     *     via a parent pointer SNAPSHOT taken before the ctx can be pooled
     *     (pool push overlays _nova_parent_scope with the freelist next-ptr).
     *   - wait: supervised_run_impl tail (next to the pending_driver_jobs
     *     wait) + drain_main_scope, acquire loads.
     * Single-thread baseline: stays 0 forever, behaviour identical. */
    nova_atomic_int pending_sweeps;
    int join_owner; /* immutable, published with the scope */
    /* Plan 44.5 Layer 5: atomic first_error для cross-worker error
     * propagation. Worker fiber на throw делает CAS (NULL → err_msg);
     * первый wins. После CAS — sets cancel_requested = true для
     * cooperative cancel других fiber'ов в scope.
     *
     * NULL = no error. Read через nova_aptr_load(acquire) в main thread
     * после `pending_remote == 0` — корректный happens-before.
     *
     * Plan 49 Ф.5, corrected (registry 221.1, the child error report
     * published in two steps): kind + reason + payload + tid are stored
     * (RELEASE) BEFORE the CAS on msg publishes them; the writers are
     * serialized on child_lock. Reader (main supervised_run) takes the
     * pointer and the fields as one snapshot
     * (nova_scope_first_error_snapshot). USER-precedence: см.
     * nova_fiber_report_atomic_kinded
     * — compare-kind CAS-loop overwrite CANCEL→USER. */
    nova_atomic_ptr first_error_atomic;
    NovaFiberErrorMeta first_error_atomic_message; /* protected by child_lock */
    NovaThrowKind   first_error_atomic_kind;     /* USER (default) или CANCEL */
    void*           first_error_atomic_reason;   /* box'нутый T для CANCEL */
    /* Plan 83.10 (2026-05-25): fix [M-83.10-armed-user-throw-routing].
     * Typed throw (NOVA_THROW_USER_TYPED) needs payload + tid для proper
     * handler dispatch на main re-throw. Без этих полей `throw 42` под
     * armed M:N теряет int payload — main's nova_throw(str) bypasses
     * typed handler dispatch chain.
     *
     * Worker fiber catch (emit_spawn): writes payload + tid alongside
     * msg + kind. Main supervised_run_impl reads when re-throwing —
     * if kind == USER_TYPED → call nova_throw_typed(msg, payload, tid)
     * instead of nova_throw(str), preserving typed handler dispatch. */
    void*           first_error_atomic_payload;  /* Plan 83.10: typed payload */
    NovaTypeId      first_error_atomic_tid;      /* Plan 83.10: payload type ID */
    /* Plan 44.5 Layer 5 park/wake: M:N fiber re-dispatch hook.
     * Set by runtime.c on worker scopes (в nova_runtime_init).
     * NULL = single-thread scope (main thread, test scopes) — no M:N.
     *
     * Protocol: nova_sched_wake calls this after clearing parked[slot].
     *   same-thread (timer close_cb): owner deque push — wait-free.
     *   cross-thread (channel send from another worker): mutex-protected
     *   pending list + uv_async_send → worker drains on next iteration.
     *
     * ctx: opaque NovaWorker* set alongside this pointer. */
    void (*dispatch_ready)(void* ctx, mco_coro* co);
    void*  dispatch_ctx;
    /* Plan 44.5 L5: GC pin для remote SpawnCtx (M:N spawn path).
     * До worker resume SpawnCtx unrooted (deque malloc + coro calloc).
     * Pin в parent supervised scope's ctx_pins (на main stack →
     * reachable via thread root scan). Lazy-alloc + capacity-doubling. */
    void**  ctx_pins;
    int     ctx_pins_count;
    int     ctx_pins_cap;
    /* Plan 65 Ф.10: reverse-pointer back to the CancelToken currently bound
     * to this scope. Set in nova_cancel_token_bind, cleared in unbind.
     * Used by runtime to discover the cancel-token from inside arbitrary
     * blocking-resource constructors (e.g. ChanReader.close_after timers)
     * without threading the token through every call site.
     *
     * NULL = scope has no bound cancel-token (top-level main, or
     * supervised { ... } without `cancel:` arg). Resource constructors
     * gracefully skip cancel-registration in that case.
     *
     * Forward-declared as void* — actual type is `NovaCancelToken*` (declared
     * after this struct). Set/cleared via nova_cancel_token_bind/unbind. */
    void*   bound_token;

    /* [221.1 #2050] pre-cancel latch for DIRECT-body waits. A cancel
     * delivered to a lexically nested `supervised` scope `q` reaches the
     * owner coroutine's op through (q->owner_scope, q->owner_slot) — see
     * `owner_scope` below. Delivered while that slot is idle (the body has
     * not reached its first wait yet, or is between two waits), it used to
     * be dropped and the next wait then blocked for its full term. The
     * request is now COUNTED here, on the OWNER scope, per slot: every
     * wait that later registers on that slot interrupts at once. Counter
     * per slot (not a flag): several nested scopes of one coroutine may
     * each hold a delivery; the count drops back to zero when the LAST of
     * them exits. Guarded by `pre_cancel_lock`; the count is read by the
     * registering coroutine and written by the cancelling thread, so both
     * sides take the lock (nova_sched.h, `nova_sched_pre_cancel*`). */
    struct NovaPreCancel* pre_cancels;      /* owner-side {slot,count}[] */
    int                   pre_cancel_count;
    int                   pre_cancel_cap;
    nova_atomic_int       pre_cancel_lock;
    /* [221.1 #2050] deliveries this scope made to its owner's latch and
     * did not take back yet, and the mark that the scope has released
     * them and takes no more. Both are read and written only inside the
     * owner's `pre_cancel_lock` (nova_sched.h). */
    nova_atomic_int       pre_cancel_deliveries;
    nova_atomic_bool      pre_cancel_closed;
    /* #2159: linked only while this block holds its owner's latch.
     * Both fields belong to the owner's pre_cancel_lock. */
    struct NovaFiberQueue* pre_cancel_next;
    void* pre_cancel_reason;

    /* Plan 83.11 Ф.3: linked-list head of armed sleeps in this scope.
     * Driver-thread only mutator (insert при ARM_SLEEP, unlink при close_cb).
     * Cancel walks list (driver-side, single thread). NULL = no armed sleeps. */
    struct NovaSleepState* armed_sleeps_head;

    /* Plan 83.11 Ф.3.B: spinlock protecting nova_scope_alloc_slot /
     * nova_scope_free_slot from concurrent access.
     *
     * nova_scope_alloc_slot is called from EACH fiber's preamble, which runs
     * on a worker thread. Under M:N (16 workers), 16 fibers can call alloc_slot
     * simultaneously on the same scope. The original scan+grow+assign was
     * completely non-atomic: two workers could both see fibers[i]==NULL, both
     * claim slot i, and one overwrites the other's entry. The overwritten fiber
     * gets a WRONG-FIBER close_cb → wake skipped → hangs forever.
     *
     * 0 = unlocked, 1 = locked. CAS 0→1 to acquire, store 0 to release. */
    nova_atomic_int slot_lock;

    /* Plan 83.11 §12.31: outstanding CANCEL_SCOPE jobs that reference this
     * scope, held by the driver thread. NovaFiberQueue is stack-allocated by
     * codegen (one per `supervised { ... }` block). If main returns from
     * nova_supervised_run_impl while the driver still holds a CANCEL_SCOPE
     * job that points here, the scope memory is reused (next stack frame)
     * and the driver's deref reads garbage → SEGV (see §12.30 cdb / §12.31
     * VEH localization: crash in `_nova_driver_handle_cancel_scope` at the
     * CAS `&st->stage` where `st = scope->armed_sleeps_head` is now wild).
     *
     * Lifetime contract: incremented (ACQ_REL) before nova_driver_submit_job
     * in `_nova_cancel_via_driver`; decremented (RELEASE) at the end of
     * `_nova_driver_handle_cancel_scope`. The owner waits for an ACQUIRE
     * read of zero before returning, so the driver never sees a dead frame. */
    nova_atomic_int pending_driver_jobs;
    /* Protected by the driver acknowledgement lock. One consumer owns
     * the scope, either a parked fiber or a record in the owner pump. */
    struct NovaDriverAckWait* driver_ack_wait;
    int driver_ack_owner;

    /* Plan 174 (D349): scope deadline — absolute monotonic-clock nanoseconds
     * (uv_hrtime() epoch). 0 = no deadline. Set by codegen for
     * `supervised(deadline:/timeout:)`; inherited (min-combined) from the
     * enclosing scope by nova_scope_init so a deadline propagates into nested
     * scopes and an inner scope can only TIGHTEN, never extend, the outer
     * deadline. nova_supervised_run_impl arms a bounded uv_run wait against
     * it, delivers scope-cancel on expiry, and throws a typed `TimeoutError`.
     * Not atomic: single-owner (the scope's own driving thread reads it;
     * the deadline callback runs inline on that same loop). */
    int64_t deadline_ns;

    /* Plan 174 (D349): the enclosing `_nova_active_scope` captured at
     * nova_scope_init (before this scope makes itself active). Restored by
     * nova_supervised_run_impl on EVERY exit path — crucially the re-throw /
     * interrupt / timeout longjmp paths, where codegen's own
     * `_nova_active_scope = prev` line is skipped. Without this a caught throw
     * (e.g. TimeoutError) would leave _nova_active_scope dangling at this
     * scope's freed stack frame, and the next scope_init would inherit a
     * garbage deadline_ns from it. NULL for the top-level scope. */
    struct NovaFiberQueue* saved_active_scope;

    /* Plan 221.1 №165: the OWNER coroutine's REAL (scope,slot) identity —
     * `_nova_active_scope`/`_nova_active_slot` snapshotted at nova_scope_init
     * time, BEFORE this scope's own body runs. The rejected-approach comment
     * above nova_scope_pin_ctx (fibers.h ~1148, "Plan 221.1 №162") established
     * that `_nova_active_scope`/`_nova_active_slot` are deliberately NOT
     * repointed at this scope for the duration of body-statement execution —
     * a direct (non-`spawn`) blocking op written in the body therefore parks
     * under the OWNER's real ambient identity, not under this scope. These
     * two fields capture exactly that identity (plain-value copy, constant
     * for the whole body-execution window — nothing repoints the TLS in
     * between, so no staleness within one scope's lifetime): this scope's
     * own cancel/deadline machinery uses them to reach — and interrupt — a
     * direct blocking op parked there, via nova_sched_cancel_pending_slot.
     * See nova_scope_deliver_cancel / nova_scope_arm_early_deadline. NULL
     * only if scope_init somehow ran with no ambient scope at all (not
     * expected in user code, D92). */
    struct NovaFiberQueue* owner_scope;
    int                    owner_slot;
    /* Plan 221.1 №165: opaque handle (NovaEarlyDl*) to a lazily-armed,
     * self-cleaning libuv timer that fires this scope's `timeout:`/
     * `deadline:` even while the OWNER is still executing body statements —
     * i.e. BEFORE nova_supervised_run_impl's join loop (which owns the
     * LATER, already-correct deadline gate for registered `spawn` children)
     * has even started. NULL when no deadline is set, or once the timer has
     * fired/been disarmed. See nova_scope_arm_early_deadline /
     * nova_scope_disarm_early_deadline. */
    void* early_deadline_timer;

    /* ─── Plan 173.0 Ф.2/Ф.3: per-child retention (see NovaChildError above) ───
     * Separate index space from fibers[]/fiber_error[]/count (Ф.1, frozen).
     * Populated ONLY by the M:N remote-spawn path (nova_runtime_spawn_into /
     * nova_scope_alloc_child_slot); bootstrap/local spawn is unaffected. */
    NovaChildError* child_error;     /* dynamic [child_capacity], NULL until 1st remote spawn */
    void**          child_ctx;       /* dynamic [child_capacity] — retained SpawnCtx (Ф.3 R1-guard);
                                       * NULL entry = child still alive or completed without error
                                       * (ctx already recycled to the pool normally) */
    int             child_count;     /* next free index == number of remote children ever spawned */
    int             child_capacity;  /* allocated length of child_error[]/child_ctx[] */
    /* [p-vela2 fix, №173/№243, 2026-08-02] — root cause found by state-dump
     * (docs/plans/wip/d416-serialization-repro/README.md, "p-vela2" section):
     * nova_scope_grow_children (owner thread, called from
     * nova_scope_alloc_child_slot while the owner is STILL spawning later
     * children) reallocates child_error[]/child_ctx[] and swaps the pointer
     * with a PLAIN, unsynchronized store — while nova_fiber_report_child_
     * kinded (worker threads, for children spawned EARLIER that already
     * finished) concurrently reads `parent->child_error` and writes into
     * `parent->child_error[slot]`. If a worker's plain load of the pointer
     * happens to read the OLD array a moment before the owner's copy+swap,
     * the worker's write lands in the about-to-be-orphaned old array — the
     * grow's copy already ran (or runs after, either way slot's true state
     * loses the race) and the owner's later reads (via the swapped-in NEW
     * array) never see it. Net effect: exactly one child's failure
     * permanently vanishes from child_error[] even though pending_remote/
     * pending_sweeps both correctly count all N real completions (those
     * counters live directly on this struct, not on the reallocated
     * arrays) — matches every symptom in the README (63/64 published,
     * SEQ_CST+sleep doesn't help, ACQ_REL decrement doesn't help: it was
     * never an ordering/visibility bug, the write physically happened
     * into memory nobody reads anymore). Same spinlock shape as
     * `slot_lock` above (Plan 83.11 Ф.3.B precedent for exactly this
     * class: "two threads touching a scope-owned array without
     * serialization"). Guards: nova_scope_grow_children's copy+swap, and
     * nova_fiber_report_child_kinded's read-pointer-then-write-slot
     * section — NOT nova_scope_alloc_child_slot's post-grow field-init
     * (that touches only the BRAND NEW slot, which no worker can reference
     * yet — its ctx/ `_nova_parent_slot` are only handed to a child after
     * this call returns) nor any post-drain reader (grows are proven
     * impossible once `_drain_started`, R2 tripwire above). */
    nova_atomic_int child_lock;
    /* R2 tripwire (§EXEC risk R2): set true at the top of
     * nova_supervised_run_impl's drain loop; nova_scope_grow_children asserts
     * this is still false — proves grow-during-drain never happens (see
     * comment above NovaChildError). Debug-only cost (no-op in NDEBUG). */
    nova_bool       _drain_started;
    /* ─── Plan 173.2: supervision-as-effect ───
     * Stamped by codegen at scope entry (right after nova_scope_init, on the
     * scope's own thread, strictly BEFORE any spawn):
     *   q.has_supervisor = (_nova_handler_Supervisor != NULL);
     * true  → deferred-decision mode: a failing child's report goes ONLY to
     *         its per-slot child_error[] entry (no first_error CAS, no
     *         cancel_requested broadcast); the drive thread consults the
     *         ambient `Supervisor.on_child_fail` handler serially, one
     *         retained failure at a time (nova_supervised_process_decisions),
     *         and EXECUTES the returned Decision (Escalate/Stop).
     * false → default path, byte-parity with pre-173.2 behaviour (the
     *         supervision branches are never entered).
     * Cross-thread visibility: written before the first spawn_into on the
     * same thread; children observe it through the same publication chain
     * that already carries every other scope field (deque push/steal). */
    nova_bool       has_supervisor;
    /* Plan 173.2: re-entrancy latch for nova_supervised_process_decisions —
     * drive-thread only. Guards against a handler body that (indirectly)
     * re-enters the drive machinery. */
    nova_bool       _deciding;
    /* Plan 175 (owner TODO closure, 2026-07-10): auto-idle-advance registry
     * for `std/testing/handlers.nv` `mut_clock` virtual sleeps — see the
     * big comment block above `NovaVClockEntry` (near `nova_scope_init`)
     * for the full design. Lazy-alloc'd (NULL until the first virtual
     * sleep in this scope); deliberately NOT atomic/thread-safe — virtual-
     * clock coordination is single-threaded BY CONTRACT (docs/guide/time.md
     * "M:N-контракт": mut_clock already requires NOVA_MAXPROCS=1, which is
     * `nova test`'s default, vela_runq.h:67). A scope that never uses a mock
     * `Time` handler never touches these fields (zero overhead). */
    NovaVClockEntry* vclock_entries;
    int              vclock_count;
    int              vclock_cap;
} NovaFiberQueue;

/* Plan 22 Ф.3 (D93) + Ф.7 + Ф.8: NovaSchedState typedef.
 * Полный API — в sched.h (header-only inline). Здесь только определение
 * struct (используется в NovaFiberQueue.sched_state) + forward-deref
 * helper.
 *
 * Ф.7: arrays — dynamic, синхронно растут со scope.capacity.
 *
 * Ф.8: stop_cb возвращает NovaStopMode — sync vs async wake contract.
 * SYNC: handle полностью cleaned после stop_cb return; cancel_all_pending
 *       делает immediate unpark, fiber resume'ится сразу.
 * ASYNC: stop_cb лишь инициировал close; wake придёт от backend
 *        (uv close_cb для sleep/socket/file). cancel_all_pending
 *        НЕ делает unpark — fiber остаётся parked до backend wake.
 *
 * Use-cases (по типам пробуждающихся handle'ов):
 *  - sleep (Plan 22 Ф.4+Ф.8): ASYNC — stop_cb инициирует uv_close,
 *    wake из close_cb.
 *  - channel waitlist (Plan 21): SYNC — stop_cb отвязывает node
 *    inline, handle (waitlist node) убран immediately.
 *  - socket read (Plan 23+): ASYNC — uv_read_stop + uv_close,
 *    wake из close_cb.
 *  - file read (Plan 23+): ASYNC — uv_cancel на uv_fs_t, wake из
 *    request callback. */
typedef enum {
    NOVA_STOP_SYNC  = 0,   /* handle freed после stop_cb return; unpark immediate */
    NOVA_STOP_ASYNC = 1,   /* close initiated; wake придёт от backend, парк сохраняется */
} NovaStopMode;

typedef NovaStopMode (*NovaSchedStopCb)(void* handle);

/* ─── Plan 83-go-cmn Ф.1b: chunked, STABLE-ADDRESS park/wake storage ──
 *
 * Closes [M-83.11-grow-vs-wake-race]. The old NovaSchedState held 4 raw
 * pointers (parked/pending_handle/pending_stop_cb/pending_wake) that
 * nova_sched_grow_state REALLOCATED with plain non-atomic pointer-swaps.
 * A peer/driver thread in nova_sched_wake reading the old base between the
 * swap and the capacity update dereferenced a torn/orphaned base → CAS into
 * a dead array → lost wake → hang.
 *
 * Fix (Option C — chunked block-list): each of the 4 arrays is now backed by
 * a DIRECTORY of fixed-size CHUNKS that are allocated EXACTLY ONCE and never
 * moved/realloc'd/freed during the scope's life. Therefore the element
 * address &parked_chunks[c][o] is constant for the whole life of slot's data
 * → the torn base pointer is structurally impossible (same guarantee as the
 * Ф.1a run-queue fixed ring). Indexing stays (scope,slot): every atomic
 * access keeps its exact __ATOMIC_* ordering — only the lvalue changes
 * (st->X[slot] → *accessor(st,slot), pure address math, no fence/lock).
 *
 * Geometry: CHUNK = 64 elements (power of two) ⇒ c = slot>>6, o = slot&63
 * (shift+mask, no division). MAX_CHUNKS = 1024 ⇒ hard ceiling 65536 slots
 * per scope (>> the ~2k observed; grow aborts with a clear message if
 * exceeded, mirroring the existing nova_alloc-fail abort). The 4 directories
 * are INLINE in NovaSchedState so the struct itself is one stable heap
 * object reached via scope->sched_state. */
#define NOVA_SCHED_CHUNK        64
#define NOVA_SCHED_CHUNK_SHIFT  6
#define NOVA_SCHED_CHUNK_MASK   63
#define NOVA_SCHED_MAX_CHUNKS   1024   /* 1024*64 = 65536 slots/scope ceiling */

typedef struct NovaPendingStop {
    void* handle;
    NovaSchedStopCb callback;
    nova_atomic_int users;
    struct NovaPendingStopWait* retiring; /* under the owning scope slot_lock */
} NovaPendingStop;

typedef struct NovaSchedState {
    /* Each directory holds chunk pointers; a chunk is allocated once and its
     * pointer is __ATOMIC_RELEASE-published into the directory slot, then
     * read with __ATOMIC_ACQUIRE in the accessors. Chunks are never freed/
     * moved/realloc'd ⇒ &X_chunks[c][o] is immutable for slot's lifetime. */
    NovaPendingStop* pending_stop_chunks[NOVA_SCHED_MAX_CHUNKS];
    /* Vela В2 (the wait registry; docs/dev/mn-coding-conventions.md §16). The
     * per-slot WAITER NODE: the pointer of the fiber that is waiting under
     * this (scope, slot). Published by the parking fiber when it parks and
     * taken back when it leaves its wait, both under `wait_lock`. A wake by
     * the slot CLAIMS the node under the same lock (the cell is emptied in
     * the same critical section) and then wakes the POINTER through
     * nova_goready; the status word of that fiber is what decides whether
     * the wake is legal. Nothing here wakes a cell: the cell is the way the
     * scope finds the pointer of a fiber that has nobody else to speak for
     * it (the cancel walk, the slot-addressed legacy door), never the
     * identity of the wake.
     *
     * It replaces two things: the parked[] flag directory and the flag +
     * pointer pair they used to form. One cell is one fact ("this fiber is
     * waiting here") instead of two that could disagree -- the stale-cell
     * class of registry 221.1 (fiber_stale_cell_carrier; CountDownLatch
     * c03a38c85: a wake by a record the woken fiber had already released).
     * The fiber's own state is NOT here: it is the fiber's status word
     * (nova_fiber_word_*, В1). Every access to a cell is atomic: the lock
     * decides WHO may take the node, and the lock-free filter reads
     * (nova_sched_parked_load) stay well-formed against the writes. */
    mco_coro**       parked_co_chunks[NOVA_SCHED_MAX_CHUNKS];      /* [c][o] */
    /* The registry's lock. 0 = free, 1 = held; zero-init by nova_alloc. */
    nova_atomic_int  wait_lock;
    nova_atomic_int  grow_lock;            /* serializes chunk publication */
    int              capacity;            /* published slots = chunks_pub<<SHIFT */
} NovaSchedState;

/* Bounded acquisition of the registry lock (rule В4: no endless spin). A
 * NOVA_WAIT_LOCK_SPINS run of CAS attempts, then the OS thread sleeps for a
 * tick before the next run -- a preempted holder is never spun against. */
#define NOVA_WAIT_LOCK_SPINS 64
static inline void nova_sched_lock_word(nova_atomic_int* word) {
    for (int attempt = 0;; attempt++) {
        int32_t expected = 0;
        if (__atomic_compare_exchange_n(word, &expected, 1, false,
                                        __ATOMIC_ACQUIRE, __ATOMIC_ACQUIRE)) {
            return;
        }
        if (attempt >= NOVA_WAIT_LOCK_SPINS) uv_sleep(0);
    }
}
static inline void nova_sched_wait_lock(NovaSchedState* st) {
    nova_sched_lock_word(&st->wait_lock);
}
static inline void nova_sched_wait_unlock(NovaSchedState* st) {
    __atomic_store_n(&st->wait_lock, 0, __ATOMIC_RELEASE);
}

/* ─── Hot-path element accessors (Ф.1b) ───────────────────────────────
 *
 * Each returns the ELEMENT ADDRESS only — pure address computation. The
 * ONLY synchronization is an ACQUIRE-load of the chunk pointer, which pairs
 * with grow's RELEASE-publish (so a reader that observed slot<capacity is
 * guaranteed to see the published chunk + its zero-inited elements). NO
 * fence and NO lock is applied to the element itself — the caller's atomic
 * op (SEQ_CST store, ACQ_REL CAS, ACQUIRE load, RELEASE store) is applied
 * to the returned lvalue BYTE-IDENTICALLY to the pre-Ф.1b code.
 *
 * Returns NULL if the chunk has not been published yet; callers keep their
 * existing slot<capacity guard, which (paired with grow's publish-before-
 * capacity RELEASE) makes a non-NULL return guaranteed when slot<capacity. */
static inline NovaPendingStop* nova_sched_pending_stop_at(NovaSchedState* st, int slot) {
    int c = slot >> NOVA_SCHED_CHUNK_SHIFT, o = slot & NOVA_SCHED_CHUNK_MASK;
    NovaPendingStop* chunk = __atomic_load_n(&st->pending_stop_chunks[c], __ATOMIC_ACQUIRE);
    return chunk ? &chunk[o] : NULL;
}
/* Vela В2: element address of the per-slot waiter node (see NovaSchedState).
 * Writers hold the registry lock; a reader that will ACT on the pointer
 * takes the lock too (claim), a plain load is a diagnostic read only. */
static inline mco_coro** nova_sched_parked_co_at(NovaSchedState* st, int slot) {
    int c = slot >> NOVA_SCHED_CHUNK_SHIFT, o = slot & NOVA_SCHED_CHUNK_MASK;
    mco_coro** ch = __atomic_load_n(&st->parked_co_chunks[c], __ATOMIC_ACQUIRE);
    return ch ? &ch[o] : NULL;
}
/* Vela В2: "a fiber is waiting under this slot" -- the wait registry's cell
 * is non-NULL. A filter for walks and dumps; the wake itself claims the
 * cell under the registry lock (nova_sched_wake_registered). NULL-safe. */
static inline nova_bool nova_sched_parked_load(NovaSchedState* st, int slot) {
    mco_coro** p = nova_sched_parked_co_at(st, slot);
    return p ? (nova_bool)(__atomic_load_n(p, __ATOMIC_ACQUIRE) != NULL) : (nova_bool)0;
}

/* Capacity is published after all three chunk directories. SC is also
 * required for the wake-before-first-park handshake when an existing
 * state must grow: a publisher that misses the new capacity precedes
 * the selector's post-join SC predicate read. */
static inline int nova_sched_cap_acq(NovaSchedState* st) {
    return __atomic_load_n(&st->capacity, __ATOMIC_SEQ_CST);
}

/* NULL means no scheduler state has been published. The SC load also
 * closes the first-park handshake: a predicate publisher stores READY
 * before checking this pointer, and the waiter publishes the pointer
 * before its SC predicate recheck. Both sides cannot miss publication. */
static inline NovaSchedState* nova_sched_find_state(NovaFiberQueue* scope) {
    return scope ? __atomic_load_n(&scope->sched_state, __ATOMIC_SEQ_CST) : NULL;
}

/* Forward declarations: full implementations в sched.h (header-only).
 * Декларируем здесь чтобы supervised_run/_step и _nova_sleep_via_libuv
 * могли вызвать sched-функции (sched.h подключается ПОСЛЕ fibers.h
 * в nova_rt.h). NovaSchedStopCb уже определён выше с NovaSchedState. */
static inline NovaSchedState* nova_sched_get_state(NovaFiberQueue* scope);
static inline void nova_sched_drop_state(NovaFiberQueue* scope);
static inline void nova_sched_cancel_all_pending(NovaFiberQueue* scope);
/* Plan 221.1 №165: forward decl, definition in nova_sched.h — targeted
 * single-slot sibling of nova_sched_cancel_all_pending above. */
static inline void nova_sched_cancel_pending_slot(NovaFiberQueue* scope, int slot);
/* [221.1 #2050] forward decls, definitions in nova_sched.h (they need
 * nova_alloc, which reaches this header only through nova_rt.h). */
static inline nova_bool nova_sched_pre_cancelled(NovaFiberQueue* scope, int slot);
static inline void nova_scope_arm_pre_cancel(NovaFiberQueue* q);
static inline void nova_scope_release_pre_cancel(NovaFiberQueue* q);
/* The §12.31 wait of a scope's driver jobs, for every exit of its frame. */
static inline void nova_scope_drain_driver_jobs(NovaFiberQueue* q);
/* [221.1 №2060] forward decls, definitions in nova_sched.h: the deadline
 * timer's interrupt count, and the mark / throw pair of a direct wait. */
static inline void nova_sched_arm_deadline_interrupt(NovaFiberQueue* owner, int slot);
static inline int  nova_sched_wait_mark(NovaFiberQueue* scope, int slot);
static inline nova_bool nova_sched_wait_interrupted(NovaFiberQueue* scope, int slot, int mark);
static inline void nova_sched_note_set(void);
static inline void nova_sched_wait_cancelled(NovaFiberQueue* cancel_scope);  /* Rule V5 */
static inline void nova_sched_wait_interrupt_note(NovaFiberQueue* scope, int slot, int mark);
static inline void nova_sched_direct_after(void);
/* [221.1 №2184] publish / retract the timed block armed on the owner's slot. */
static inline void nova_sched_dl_block_push(NovaFiberQueue* owner, int slot,
                                            void* block, void** saved);
static inline void nova_sched_dl_block_pop(NovaFiberQueue* owner, int slot, void* saved);
/* Registry 221.1 No.2155: runtime.c; the debug dump of the running fiber. */
void nova_dbg_dump_current_fiber(const char* why);
/* Plan 83.4.5.1 (2026-05-23): forward decl, definition in nova_sched.h. */
static inline void nova_scope_cancel_wake_all(NovaFiberQueue* scope);
static inline int  nova_sched_count_alive(NovaFiberQueue* scope);
static inline int  nova_sched_count_parked(NovaFiberQueue* scope);
static inline int  nova_sched_count_ready(NovaFiberQueue* scope);
static inline void nova_sched_park(NovaFiberQueue* scope, int slot);
static inline void nova_sched_wake(NovaFiberQueue* scope, int slot);
/* Vela В2: claim the waiter node registered at (scope, slot) and wake that
 * fiber by its pointer. The by-slot door of the runtime's own walks. */
static inline void nova_sched_wake_registered(NovaFiberQueue* scope, int slot);
/* Vela В2: wake a known waiter by pointer, if it is the one registered at
 * the slot (sleep close_cb, blocking after_work_cb, the driver's close). */
static inline void nova_sched_wake_expected(NovaFiberQueue* scope, int slot,
                                             mco_coro* expected);
static inline nova_bool nova_sched_is_parked(NovaFiberQueue* scope, int slot);
/* Plan 83.4.1: park-with-predicate forward decl — definition in nova_sched.h. */
typedef nova_bool (*NovaParkPredicate)(void* ctx);
static inline void nova_sched_park_until(NovaFiberQueue* scope, int slot,
                                          NovaParkPredicate pred, void* ctx);
static inline void nova_sched_register_pending(NovaFiberQueue* scope, int slot,
                                                void* handle,
                                                NovaSchedStopCb stop_cb);
static inline void nova_sched_unregister_pending(NovaFiberQueue* scope, int slot);

/* Plan 83.11 Ф.3: forward decls (definitions further down in this file). */

static inline void _nova_sleep_via_driver(NovaFiberQueue* scope, int slot, nova_int ms);
/* Vela В2: the wake-then-publication order of a driver / libuv sleep's
 * close callback (defined in nova_sched.h, which follows this file). */
static inline void nova_goready_publish(mco_coro* co,
                                         void (*publish)(void*), void* publish_ctx);
static inline void _nova_cancel_via_driver(NovaFiberQueue* scope);
/* №398: targeted single-slot counterpart — see driver.h
 * NOVA_DRV_JOB_CANCEL_SLOT doc + nova_scope_deliver_cancel call site. */
static inline void _nova_cancel_via_driver_slot(NovaFiberQueue* scope, int slot);

/* Plan 22 Ф.7: grow scope arrays до new_cap. capacity-doubling.
 * Caller responsibility: вызывать ПЕРЕД увеличением count past capacity. */
static inline void nova_scope_grow(NovaFiberQueue* q, int new_cap) {
    if (new_cap <= q->capacity) return;
    /* Round up to power-of-2 либо doubling. */
    int cap = q->capacity > 0 ? q->capacity : NOVA_SCOPE_INITIAL_CAP;
    while (cap < new_cap) cap *= 2;
    /* Allocate new arrays. */
    mco_coro**           new_fibers = (mco_coro**)nova_alloc(sizeof(mco_coro*) * cap);
    void**               new_ctx    = (void**)nova_alloc(sizeof(void*) * cap);
    NovaFailFrame**      new_fail_top = (NovaFailFrame**)nova_alloc(sizeof(NovaFailFrame*) * cap);
    NovaInterruptFrame** new_interrupt_top = (NovaInterruptFrame**)nova_alloc(sizeof(NovaInterruptFrame*) * cap);
    NovaInterruptFrame** new_handler_iframe = (NovaInterruptFrame**)nova_alloc(sizeof(NovaInterruptFrame*) * cap);
    NovaFinalizerStack** new_finalizer_stack = (NovaFinalizerStack**)nova_alloc(sizeof(NovaFinalizerStack*) * cap);
    NovaEffectSnapshot** new_effect_snapshot = (NovaEffectSnapshot**)nova_alloc(sizeof(NovaEffectSnapshot*) * cap);
    NovaFiberErrorState** new_error_state = (NovaFiberErrorState**)nova_alloc(sizeof(NovaFiberErrorState*) * cap);
    const char**         new_error = (const char**)nova_alloc(sizeof(const char*) * cap);
    nova_bool**          new_did_throw = (nova_bool**)nova_alloc(sizeof(nova_bool*) * cap);
    /* Copy existing data. */
    if (q->fibers) {
        for (int i = 0; i < q->count; i++) {
            new_fibers[i]          = q->fibers[i];
            new_ctx[i]             = q->fiber_ctx[i];
            new_fail_top[i]        = q->fiber_fail_top[i];
            new_interrupt_top[i]   = q->fiber_interrupt_top[i];
            new_handler_iframe[i]  = q->fiber_handler_iframe[i];
            new_finalizer_stack[i] = q->fiber_finalizer_stack[i];
            new_effect_snapshot[i] = q->fiber_effect_snapshot[i];
            new_error_state[i]     = q->fiber_error_state[i];
            new_error[i]           = q->fiber_error[i];
            new_did_throw[i]       = q->fiber_did_throw[i];
        }
    }
    /* Init new slots to NULL/safe defaults. */
    for (int i = q->count; i < cap; i++) {
        new_fibers[i]          = NULL;
        new_ctx[i]             = NULL;
        new_fail_top[i]        = NULL;
        new_interrupt_top[i]   = NULL;
        new_handler_iframe[i]  = NULL;
        new_finalizer_stack[i] = NULL;
        new_effect_snapshot[i] = NULL;
        new_error_state[i]     = NULL;
        new_error[i]           = NULL;
        new_did_throw[i]       = NULL;
    }
    /* Swap. Old arrays — GC соберёт когда они станут unreachable. */
    q->fibers              = new_fibers;
    q->fiber_ctx           = new_ctx;
    q->fiber_fail_top      = new_fail_top;
    q->fiber_interrupt_top = new_interrupt_top;
    q->fiber_handler_iframe = new_handler_iframe;
    q->fiber_finalizer_stack = new_finalizer_stack;
    q->fiber_effect_snapshot = new_effect_snapshot;
    q->fiber_error_state   = new_error_state;
    q->fiber_error         = new_error;
    q->fiber_did_throw     = new_did_throw;
    q->capacity            = cap;
}

/* Plan 174 (D349): forward-decl of the active-scope TLS so nova_scope_init can
 * inherit the enclosing scope's deadline. Full platform-conditional definition
 * is below (~line 1660); a matching earlier extern decl is legal C. */
#ifdef _MSC_VER
__declspec(thread) extern NovaFiberQueue* _nova_active_scope_tls;
__declspec(thread) extern int             _nova_active_slot_tls;
#else
extern __thread NovaFiberQueue* _nova_active_scope_tls;
extern __thread int             _nova_active_slot_tls;
#endif
/* Registry 221.1 №1988 (class): the active scope/slot are fiber-scoped (the
 * runtime restores the fiber's own pair on resume), so their ADDRESS must be
 * re-read on the current thread at every access — see nova_rt.h,
 * "Effect-handler TLS slots". */
static inline NOVA_NOINLINE NovaFiberQueue** nova_active_scope_slot(void) {
    NOVA_SLOT_BARRIER();
    return &_nova_active_scope_tls;
}
#define _nova_active_scope (*nova_active_scope_slot())
static inline NOVA_NOINLINE int* nova_active_slot_slot(void) {
    NOVA_SLOT_BARRIER();
    return &_nova_active_slot_tls;
}
#define _nova_active_slot (*nova_active_slot_slot())

static inline void nova_scope_init(NovaFiberQueue* q) {
    q->count = 0;
    q->capacity = 0;
    q->fibers = NULL;
    q->fiber_ctx = NULL;
    q->fiber_fail_top = NULL;
    q->fiber_interrupt_top = NULL;
    q->fiber_handler_iframe = NULL;
    q->fiber_finalizer_stack = NULL;
    q->fiber_effect_snapshot = NULL;
    q->fiber_error_state = NULL;  /* Plan 201 trace-per-fiber */
    q->fiber_error = NULL;
    q->fiber_did_throw = NULL;
    q->first_error = NULL;
    q->first_error_message = nova_fiber_c_error_meta();
    q->first_error_payload = NULL;
    q->first_error_tid = NOVA_TID_NONE;
    q->first_error_suppressed = NULL;  /* 173.4 Ф.2(а) */
    nova_abool_init(&q->cancel_requested, false);  /* Plan 83.4.3/B5 */
    q->interrupt_pending = false;
    q->interrupt_via_ptr = false;
    q->interrupt_value = 0;
    q->interrupt_value_ptr = NULL;
    /* Plan 22 Ф.3 production: lazy sched_state alloc — NULL пока никто
     * не park'ился. Большинство supervised блоков не используют sleep/
     * recv => sched_state остаётся NULL, нулевой overhead. */
    q->sched_state = NULL;
    /* Plan 44.5 Layer 5: atomic counters для M:N integration.
     * Single-thread baseline (без runtime.init) — оба остаются нулевыми
     * forever, behaviour identical. */
    q->join_owner = nova_owner_join_target();
    nova_aint_init(&q->pending_remote, 0);
    nova_aint_init(&q->pending_sweeps, 0);   /* [196.6 / D466 §6 class] */
    nova_aptr_init(&q->first_error_atomic, NULL);
    q->first_error_atomic_message = nova_fiber_c_error_meta();
    q->first_error_atomic_kind = NOVA_THROW_USER;
    q->first_error_atomic_reason = NULL;
    q->first_error_atomic_payload = NULL;     /* Plan 83.10 */
    q->first_error_atomic_tid = 0;            /* Plan 83.10 */
    q->dispatch_ready = NULL;
    q->dispatch_ctx   = NULL;
    q->ctx_pins        = NULL;
    q->ctx_pins_count  = 0;
    q->ctx_pins_cap    = 0;
    q->armed_sleeps_head = NULL;  /* Plan 83.11 Ф.3 */
    nova_aint_init(&q->slot_lock, 0);  /* Plan 83.11 Ф.3.B: slot alloc spinlock */
    nova_aint_init(&q->pending_driver_jobs, 0);  /* Plan 83.11 §12.31 */
    q->driver_ack_wait = NULL;
    q->driver_ack_owner = 0;
    q->pre_cancels          = NULL;   /* [221.1 #2050] owner-side latch */
    q->pre_cancel_count     = 0;
    q->pre_cancel_cap       = 0;
    nova_aint_init(&q->pre_cancel_lock, 0);
    nova_aint_init(&q->pre_cancel_deliveries, 0);
    nova_abool_init(&q->pre_cancel_closed, false);
    /* Plan 174 (D349): inherit the enclosing scope's deadline. At scope_init
     * time _nova_active_scope still points at the PARENT scope (the child sets
     * it to itself only after init), so a nested scope automatically picks up
     * an ambient deadline — including plain `supervised {}` blocks (no codegen
     * change). Scopes with their own `deadline:`/`timeout:` tighten this via
     * nova_deadline_combine right after init. Top-level scope: parent NULL → 0. */
    q->deadline_ns = _nova_active_scope ? _nova_active_scope->deadline_ns : 0;
    /* Plan 174 (D349): capture the enclosing active scope for longjmp-safe
     * restore in nova_supervised_run_impl (parent at init time; codegen sets
     * _nova_active_scope=&q only AFTER init). */
    q->saved_active_scope = _nova_active_scope;
    /* Plan 221.1 №165: snapshot the OWNER's REAL (scope,slot) identity —
     * see the field doc above `owner_scope`/`owner_slot`. Same timing as
     * saved_active_scope (before codegen does anything else), same
     * plain-value-copy safety (no cleanup needed on any exit path — dies
     * with q's own stack frame). */
    q->owner_scope = _nova_active_scope;
    q->owner_slot  = _nova_active_slot;
    q->early_deadline_timer = NULL;
    /* [221.1 №TBD-d] was never initialized: a scope that never ran
     * nova_cancel_token_bind carried stack/heap garbage here, and the
     * cancel-resource discovery in Nova_Time_after (channels.h) read it as
     * a NovaCancelToken* — deterministic SIGSEGV for
     * `ChanReader.close_after` called directly in the main fiber body
     * (probe: registry entry). NULL = "no bound token", the documented
     * empty value. */
    q->bound_token = NULL;
    /* Plan 173.0 Ф.2/Ф.3: per-child retention — lazy-alloc'нутся в
     * nova_scope_alloc_child_slot (первый remote spawn). Idle scope
     * (никогда не spawn'ил remote-ребёнка) = нулевой overhead. */
    q->child_error    = NULL;
    q->child_ctx      = NULL;
    q->child_count    = 0;
    q->child_capacity = 0;
    nova_aint_init(&q->child_lock, 0);  /* [p-vela2 fix, №173/№243] */
    q->_drain_started = false;
    /* Plan 173.2: default = no supervisor (byte-parity path). Codegen stamps
     * has_supervisor right after this call when a Supervisor handler is
     * ambient at scope entry. */
    q->has_supervisor = false;
    q->_deciding      = false;
    /* Plan 175 (owner TODO closure, 2026-07-10): virtual-clock auto-idle-
     * advance registry — lazy-alloc'd (NULL until first virtual sleep),
     * see NovaVClockEntry comment above. */
    q->vclock_entries = NULL;
    q->vclock_count   = 0;
    q->vclock_cap     = 0;
    /* Plan 22 Ф.7: arrays — lazy alloc'нутся в nova_fiber_spawn_into.
     * Idle scope (count=0) = ~100 bytes на стеке. */
}

/* [221.1 #38 / M-sequential-serve-instances-stale-state] (2026-07-23):
 * hermetic init for RUNTIME-CONTAINER scopes (per-worker `w->scope`, the
 * orphan scope) — long-lived bookkeeping structs that are NOT semantic
 * children of whatever user scope happens to be `_nova_active_scope` at
 * their (lazy) creation. Plain nova_scope_init inherits the ambient D349
 * deadline (fibers.h:~875) + captures `saved_active_scope` — both are
 * snapshots of the ARMING call-site. The worker pool arms lazily on the
 * FIRST `spawn` of the process; if that happens inside a
 * `supervised(timeout:)` block, every worker's process-lifetime scope is
 * born with that block's absolute deadline baked in. Any LATER nested
 * `supervised{}`/`supervised(deadline:)` scope_init'd on a worker fiber
 * (ambient = `w->scope`) then inherits the long-EXPIRED deadline →
 * nova_deadline_combine keeps the earlier (stale) point → instant bogus
 * TimeoutError in an unrelated later test/request. Proven by live trace on
 * scratch38/repro38g2 (sequential serve instances, 221.1 #38).
 * Deadline/cancel enforcement for real children goes through their
 * `_nova_parent_scope` (deliver_cancel walk / pending_remote), never
 * through the worker scope's own deadline — clearing these fields loses
 * nothing. `saved_active_scope` is likewise cleared: it would otherwise
 * dangle at the armer's C stack frame for the rest of the process.
 * [221.1 #2050] `owner_scope`/`owner_slot` go the same way, and here the
 * stale snapshot stopped being harmless: the orphan scope's owner was the
 * armer's stack frame, gone long before the exit drain delivered a cancel
 * to it — a read through it hit whatever lived there now, and the
 * pre-cancel latch (which counts on the owner's slot) wrote to it. A
 * container has no body of its own, so it has no owner identity to keep. */
static inline void nova_scope_init_container(NovaFiberQueue* q) {
    nova_scope_init(q);
    q->deadline_ns = 0;
    q->saved_active_scope = NULL;
    q->owner_scope = NULL;
    q->owner_slot  = -1;
}

/* Plan 175 (owner TODO closure, 2026-07-10): virtual-clock registry helpers.
 * See the NovaVClockEntry comment block above for the full design. These
 * are deliberately simple/non-atomic (single-thread contract, see there). */

/* Registers `deadline_ms` for the calling fiber; returns the index to pass
 * to `nova_vclock_check_and_consume`/later bookkeeping. Always appends (no
 * free-slot reuse) — test-scale usage, bounded by total sleep() calls in
 * one scope's lifetime; the scope itself is freed at block-exit. */
static inline int nova_vclock_register(NovaFiberQueue* scope, mco_coro* co, int64_t deadline_ms) {
    if (scope->vclock_count >= scope->vclock_cap) {
        int new_cap = scope->vclock_cap > 0 ? scope->vclock_cap * 2 : 8;
        NovaVClockEntry* grown = (NovaVClockEntry*)nova_alloc(sizeof(NovaVClockEntry) * (size_t)new_cap);
        for (int i = 0; i < scope->vclock_count; i++) grown[i] = scope->vclock_entries[i];
        scope->vclock_entries = grown;
        scope->vclock_cap = new_cap;
    }
    int idx = scope->vclock_count++;
    scope->vclock_entries[idx].deadline_ms = deadline_ms;
    scope->vclock_entries[idx].co = co;
    scope->vclock_entries[idx].fired = false;
    scope->vclock_entries[idx].used = true;
    return idx;
}

/* Count of entries still `used` (registered, not yet fired+consumed) —
 * i.e. how many alive fibers of this scope are CURRENTLY blocked in
 * `nova_vclock_park_until`. Compared against `nova_vclock_alive_count`
 * below to detect "everyone is virtually parked" idle. */
static inline int nova_vclock_pending_count(NovaFiberQueue* scope) {
    int n = 0;
    for (int i = 0; i < scope->vclock_count; i++) {
        if (scope->vclock_entries[i].used) n++;
    }
    return n;
}

/* Total alive-fiber count for THIS scope, spanning BOTH bookkeeping
 * schemes fibers can be spawned under:
 *  - Local/bootstrap path (`nova_fiber_spawn_into`) — tracked in
 *    `scope->fibers[]`/`count`, queried via `nova_sched_count_alive`
 *    (forward-declared above, defined in nova_sched.h).
 *  - Default ARMED M:N path (`nova_runtime_spawn_into`, auto-armed on
 *    first `spawn` — Plan 83.2/173.0) — these children are NEVER added
 *    to `scope->fibers[]`/`count` at all (separate `child_error[]`/
 *    `child_ctx[]` index space, runtime.c `nova_runtime_spawn_into`);
 *    `nova_sched_count_alive` is BLIND to them. The scope's own
 *    `pending_remote` atomic counter (incremented before the push,
 *    decremented on completion — same counter the drain/join loop
 *    already waits on for `== 0`) is the correct "still alive" signal
 *    for this path.
 *
 * A scope with `spawn`ed fibers under the (typical, auto-armed) default
 * therefore has `nova_sched_count_alive(scope) == 0` always — using ONLY
 * that (as an earlier iteration of this function did) makes ANY single
 * registered vclock entry look like "the whole scope is idle" the moment
 * the FIRST fiber parks, regardless of how many siblings are still about
 * to register — firing prematurely, in spawn order instead of deadline
 * order. Summing both counters fixes this: `pending_remote` was already
 * incremented for ALL siblings before the drain/join point is reached
 * (codegen emits every `spawn` statement before the scope's join —
 * same invariant the R2 tripwire in `nova_scope_grow_children` relies
 * on), so by the time the FIRST fiber's body starts running, the total
 * is already final. */
static inline int nova_vclock_alive_count(NovaFiberQueue* scope) {
    return nova_sched_count_alive(scope) + (int)nova_aint_load(&scope->pending_remote);
}

/* Fires the entry (or entries, on an exact deadline tie) with the smallest
 * deadline among still-pending entries. No-op if there are none. Called
 * whenever a virtually-parked fiber observes the scope is fully idle
 * (see `nova_vclock_park_until`) — may fire a DIFFERENT fiber's entry
 * than the caller's own. */
static inline void nova_vclock_fire_earliest(NovaFiberQueue* scope) {
    int64_t min_deadline = 0;
    nova_bool found = false;
    for (int i = 0; i < scope->vclock_count; i++) {
        if (!scope->vclock_entries[i].used) continue;
        if (!found || scope->vclock_entries[i].deadline_ms < min_deadline) {
            min_deadline = scope->vclock_entries[i].deadline_ms;
            found = true;
        }
    }
    if (!found) return;
    for (int i = 0; i < scope->vclock_count; i++) {
        if (scope->vclock_entries[i].used && scope->vclock_entries[i].deadline_ms == min_deadline) {
            scope->vclock_entries[i].fired = true;
        }
    }
}

/* Called by the parked fiber itself (via its own `idx`), on every
 * re-resume, until it observes `fired`. Consumes (frees) its own slot the
 * moment it observes the fire — never touches another fiber's entry. */
static inline nova_bool nova_vclock_check_and_consume(NovaFiberQueue* scope, int idx) {
    if (!scope->vclock_entries[idx].fired) return false;
    scope->vclock_entries[idx].used = false;
    return true;
}

/* Plan 44.5 Layer 5 park/wake: alloc/free slots in a worker scope.
 *
 * Worker-spawned fibers need a slot in the worker's NovaFiberQueue so
 * that nova_sched_park/wake can track their parked state (used by
 * Time.sleep and Channel.recv). These functions are called from the
 * fiber's entry function (codegen-emitted preamble/epilogue).
 *
 * Reuses freed slots (fibers[i] == NULL) to avoid unbounded growth
 * when fibers complete and new ones spawn. */
/* Forward-decl: nova_sched_grow_state / nova_sched_get_state defined in
 * sched.h (included AFTER fibers.h). Used by alloc_slot when growing scope
 * arrays, and by _nova_sleep_via_driver to pre-initialize sched_state before
 * driver job submission (Plan 83.11 Phase A fix). */
static inline void nova_sched_grow_state(NovaFiberQueue* scope, int new_cap);
static inline NovaSchedState* nova_sched_get_state(NovaFiberQueue* scope);
static inline int nova_scope_alloc_slot(NovaFiberQueue* scope, mco_coro* co) {
    /* Plan 83.11 Ф.3.B: spinlock — alloc_slot is called concurrently from
     * fiber preambles (one per worker thread). Without serialization, two workers
     * can both see fibers[i]==NULL and both claim slot i; the loser's fiber gets
     * a WRONG-FIBER close_cb → wake skipped → permanent hang. */
    int _sl_exp = 0;
    while (!__atomic_compare_exchange_n(
                &scope->slot_lock, &_sl_exp, 1,
                false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        _sl_exp = 0;
    }

    void* user = mco_get_user_data(co);  /* SpawnCtx — must be GC-rooted */
    for (int i = 0; i < scope->count; i++) {
        if (scope->fibers[i] == NULL) {
            /* Plan 83.11 fix: check for stale parked/pending_wake before reuse.
             * If parked[i]=true while fibers[i]=NULL, the original fiber is still
             * alive in mco_yield and its close_cb hasn't fired yet. Reusing this
             * slot would cause close_cb to see WRONG-FIBER and skip the wake,
             * leaving the original fiber permanently stuck in mco_yield.
             *
             * Fix: SKIP stale slots entirely. close_cb (Fix B in driver.c) will
             * clear parked[i] and directly dispatch the original fiber when the
             * timer fires. After parked[i]=false, the slot becomes eligible for
             * reuse by the next alloc_slot call. */
            {
                NovaSchedState* _das = nova_sched_find_state(scope);
                if (_das && i < _das->capacity) {
                    /* Plan 83-go-cmn Ф.2 (correction #5): the new skip-stale
                     * predicate is parked[i] ALONE (the pending_wake signal is
                     * deleted). parked[i] is set at gopark and cleared only by the
                     * goready winner / cancel / driver close_cb, so while it is
                     * true the original fiber is still parked (alive in mco_yield)
                     * and its parked_co[i] carrier still points to it. Reusing the
                     * slot now would let a wake/cancel resolve the WRONG identity.
                     * Skipping keeps the slot pinned until the genuine wake clears
                     * parked[i] — at which point parked_co[i] is also NULL'd, so the
                     * NULL'd-but-alive window is handled by the by-co wake (driver
                     * Fix-B dispatches expected_co directly; cancel/primitive wake
                     * uses parked_co[i], never fibers[i]). */
                    bool _das_pk = nova_sched_parked_load(_das, i);
                    if (_das_pk) {
                        /* Skip: do NOT reset parked, do NOT assign co here. The
                         * genuine wake (close_cb Fix-B / goready) clears parked[i]
                         * and dispatches the original fiber; after that the slot
                         * becomes eligible for reuse. */
                        continue;
                    }
                }
            }
            scope->fibers[i]               = co;
            scope->fiber_ctx[i]            = user;  /* GC root: SpawnCtx pinned */
            scope->fiber_fail_top[i]       = NULL;
            scope->fiber_interrupt_top[i]  = NULL;
            scope->fiber_handler_iframe[i] = NULL;
            scope->fiber_finalizer_stack[i]= NULL;
            scope->fiber_effect_snapshot[i]= NULL;
            /* Plan 201 trace-per-fiber: fresh per-fiber error-diag bucket
             * (fresh fiber = no in-flight error yet) + point the active
             * TLS pointer at it NOW — this call runs INSIDE the fiber's
             * own preamble (first resume, before any user body statement
             * that could throw), so by the time user code starts running
             * `_nova_error_state_p` already targets this slot's OWN
             * bucket instead of the calling worker's ambient one. */
            scope->fiber_error_state[i]    =
                (NovaFiberErrorState*)nova_alloc(sizeof(NovaFiberErrorState));
            _nova_error_state_p = scope->fiber_error_state[i];
            scope->fiber_error[i]          = NULL;
            scope->fiber_did_throw[i]      = NULL;
            __atomic_store_n(&scope->slot_lock, 0, __ATOMIC_RELEASE);
            return i;
        }
    }
    /* No free slot — grow arrays and take the next index. */
    if (scope->count >= scope->capacity) {
        nova_scope_grow(scope, scope->count + 1);
        nova_sched_grow_state(scope, scope->capacity);
    }
    /* FIX 83.10.2: Write fibers[slot]=co (and all other slot fields) BEFORE
     * incrementing count. nova_runtime_cancel_worker_fibers reads count then
     * reads fibers[j] — if count++ came first there is a window where a
     * concurrent scanner sees count=N+1 but fibers[N]=NULL and skips the slot.
     * Release store on count ensures all preceding stores are visible to any
     * thread that subsequently observes count=slot+1 (acquire-read). */
    int slot = scope->count;          /* read index; do NOT increment yet */
    scope->fibers[slot]               = co;
    scope->fiber_ctx[slot]            = user;       /* GC root: SpawnCtx pinned */
    scope->fiber_fail_top[slot]       = NULL;
    scope->fiber_interrupt_top[slot]  = NULL;
    scope->fiber_handler_iframe[slot] = NULL;
    scope->fiber_finalizer_stack[slot]= NULL;
    scope->fiber_effect_snapshot[slot]= NULL;
    /* Plan 201 trace-per-fiber: see reuse-path comment above. */
    scope->fiber_error_state[slot]    =
        (NovaFiberErrorState*)nova_alloc(sizeof(NovaFiberErrorState));
    _nova_error_state_p = scope->fiber_error_state[slot];
    scope->fiber_error[slot]          = NULL;
    scope->fiber_did_throw[slot]      = NULL;
    /* Release store: makes slot visible to other threads only after all
     * field writes above are complete (prevents compiler and CPU reordering
     * on non-TSO architectures; on x86 TSO the hardware guarantees it but
     * a compiler fence is still required). */
    __atomic_store_n(&scope->count, slot + 1, __ATOMIC_RELEASE);
    __atomic_store_n(&scope->slot_lock, 0, __ATOMIC_RELEASE);
    return slot;
}

static inline void nova_scope_free_slot(NovaFiberQueue* scope, int slot) {
    /* Acquire-load: pairs with alloc_slot's release-store of count (the
     * gate runs before slot_lock is taken, so the lock cannot order it). */
    if (!scope || slot < 0 || slot >= __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE)) return;
    /* Plan 83.11 Ф.3.B: lock so alloc_slot's scan cannot observe this slot
     * as NULL while we are in the middle of other epilogue work (GC root clear).
     * Without the lock, a concurrent alloc_slot could claim this slot before
     * fiber_ctx is cleared, then overwrite it. */
    int _sl_exp = 0;
    while (!__atomic_compare_exchange_n(
                &scope->slot_lock, &_sl_exp, 1,
                false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        _sl_exp = 0;
    }
    scope->fibers[slot]    = NULL;
    scope->fiber_ctx[slot] = NULL;  /* release SpawnCtx GC root */
    __atomic_store_n(&scope->slot_lock, 0, __ATOMIC_RELEASE);
    /* sched_state parked[slot] is already false (wake cleared it). */
    /* Test door (Vela W1): a fixture may wait for this event. Inert unless
     * a fixture armed it. */
    _nova_test_park_door_slot_freed((void*)scope);
}

/* Plan 221.1 №162 [REJECTED APPROACH — kept as a comment, not code, so the
 * next person doesn't re-discover the same dead end]: a `supervised{}`
 * body's OWN statements run inline on the SAME coroutine that entered the
 * block, with no slot reserved for them in the fresh (count==0) scope — a
 * direct blocking op (no `spawn`) then failed `nova_sched_park`'s
 * `slot < scope->count` check and aborted. The tempting fix is a function
 * HERE that registers the calling coroutine as a real slot of the new scope
 * (mirroring how `emit_nova_main_scoped_inner` spawns the main body AS A
 * FIBER into `_nova_main_scope`) — an earlier revision of this fix did
 * exactly that (`nova_scope_alloc_body_self_slot`, alloc_slot(new_scope, co)
 * + repoint `_nova_active_slot`) and it is WRONG: it registers the SAME
 * coroutine under a SECOND scope's bookkeeping while the coroutine's REAL
 * driver — whichever scope's `nova_supervised_step` (or bare `main()`) is
 * actually `mco_resume`-ing it right now — keeps consulting ITS OWN
 * bookkeeping, sees no parked bit set there once the direct block yields,
 * and resumes the coroutine again while it is genuinely parked elsewhere.
 * Confirmed empirically: the abort turned into a hang (the double-resume
 * corrupts the intended single-winner park/wake protocol), not a fix.
 *
 * The actual fix (`emit_supervised`, emit_c.rs) is to NOT swap
 * `_nova_active_scope`/`_nova_active_slot` at all for the body-statement-
 * execution window — they already correctly hold this coroutine's REAL,
 * currently-driven (scope,slot), inherited from whoever resumed it, which
 * is exactly what a direct blocking op must park on. See emit_c.rs's
 * `emit_supervised` doc comment for the full reasoning. */

/* Plan 44.5 L5: pin SpawnCtx в parent supervised scope ctx_pins для
 * GC root protection в окне между nova_runtime_spawn_into и worker
 * resume'ом fiber'а. */
static inline void nova_scope_pin_ctx(NovaFiberQueue* scope, void* ctx) {
    if (!scope || !ctx) return;
    if (scope->ctx_pins_count >= scope->ctx_pins_cap) {
        int new_cap = scope->ctx_pins_cap > 0 ? scope->ctx_pins_cap * 2 : 16;
        /* Plan 83.11 §11.6 V2 fix (2026-06-08) [M-83.11-cancel-token-bound-race-2k]:
         * uncollectable allocation для ctx_pins array. Под high fiber count
         * (N≥2k spawns) array growth (16→32→64→...→1024+) triggers many GC
         * cycles. Pre-fix nova_alloc'd array sometimes lost root coverage
         * под heavy allocation pressure — Boehm conservative scanner could
         * miss the pointer-chain `stack-scope → ctx_pins → tokens` during
         * Mark phase, reclaiming tokens. Result: token memory reused for
         * SpawnCtx, struct overlap at offset 8 (bound_scope vs worker_slot)
         * → panic "token already bound to a live scope".
         *
         * Fix: allocate ctx_pins[] array via nova_alloc_uncollectable. Array
         * never reclaimed → tokens stored within always reachable. Array
         * still pointer-scanned (GC_malloc_uncollectable returns scanned
         * memory, just not swept). Old array becomes garbage on growth but
         * также uncollectable — small per-scope leak (~16-1024 ptrs *
         * 8 bytes = 128B-8KB tail). Acceptable: each supervised scope
         * is finite + scopes are typically not in tight loops. Тоkens
         * themselves now safely use nova_alloc (collectable) — ctx_pins
         * holds them alive. */
        void** new_pins = (void**)nova_alloc_uncollectable(sizeof(void*) * (size_t)new_cap);
        if (scope->ctx_pins) {
            for (int i = 0; i < scope->ctx_pins_count; i++) {
                new_pins[i] = scope->ctx_pins[i];
            }
            /* Free OLD uncollectable array to avoid per-scope geometric leak.
             * Old array's contents already copied — каждый ctx still alive via
             * new_pins entry (+ optional stack/other GC roots). */
            nova_free_uncollectable(scope->ctx_pins);
        }
        for (int i = scope->ctx_pins_count; i < new_cap; i++) {
            new_pins[i] = NULL;
        }
        scope->ctx_pins     = new_pins;
        scope->ctx_pins_cap = new_cap;
    }
    scope->ctx_pins[scope->ctx_pins_count++] = ctx;
}

/* Plan 173.0 Ф.2: grow child_error[]/child_ctx[] to at least new_cap slots.
 *
 * [M-mn-spawnctx-corruption-cancel-wake] fix (Plan 211 family): child_ctx[]
 * used to be nova_alloc_uncollectable'd (see git history for the original
 * "same discipline as ctx_pins" reasoning) — WRONG: that reasoning conflated
 * "the SpawnCtx entries pointed-to must survive GC pressure" (true, and
 * already guaranteed independently — they are themselves allocated via
 * nova_spawn_pool_acquire -> nova_alloc_uncollectable, a SEPARATE concern)
 * with "the child_ctx ARRAY ITSELF must be uncollectable" (false — the array
 * is reachable for exactly as long as `scope` is, via the same conservative-
 * stack-scan/GC-root path every other nova_alloc'd NovaFiberQueue field
 * already relies on; nova_alloc's normal GC-scanned memory finds the boxed
 * SpawnCtx pointers inside it just fine). Making the array itself
 * uncollectable had a hazardous side effect: at NOVA_SCOPE_INITIAL_CAP=16
 * (fibers.h above), the FIRST grow allocates exactly 16*sizeof(void*)=128
 * bytes — the SAME Boehm uncollectable size-class SpawnCtx itself pools
 * through (nova_spawn_pool_class_size[1]=128, runtime.c). Every subsequent
 * grow (32/64/...) freed the previous uncollectable buffer via
 * nova_free_uncollectable (= GC_free), handing that exact 128-byte block
 * back to Boehm's internal free list for the SAME size-class SpawnCtx draws
 * fresh allocations from during a spawn storm (2000 concurrent spawns,
 * pos_fibers_per_worker_concurrent.nv) — gdb confirmed SIGSEGV inside
 * GC_generic_malloc_uncollectable dereferencing a corrupted free-list link
 * on a FRESH (never-before-Nova-recycled) 128-byte allocation, and a
 * separately-observed garbage `_nova_fiber_scope` surfacing later at
 * cancel-wake time is consistent with an EARLIER-corrupted SpawnCtx handed
 * out from that same reused block, only detonating once its fields are
 * actually read. child_ctx[] switched to nova_alloc (regular GC-collectable,
 * scanned) — removes the size-class collision entirely; nothing else about
 * the array's semantics (copy-on-grow, NULL-init tail) changes.
 *
 * R2 tripwire (§EXEC risk R2): asserts !scope->_drain_started. Every remote
 * child is spawned into the scope on the calling thread BEFORE the drain
 * loop starts (nova_supervised_run_impl sets _drain_started=true at loop
 * entry) — a spawned child's body has no reference to the parent's
 * stack-local NovaFiberQueue, so it structurally cannot call back into this
 * grow path during drain. The assert proves that invariant holds instead of
 * silently trusting it — if it ever fires, the fix is chunked stable-address
 * storage (Option A fallback, §EXEC risk R2), NOT loosening this assert. */
static inline void nova_scope_grow_children(NovaFiberQueue* scope, int new_cap) {
    if (new_cap <= scope->child_capacity) return;
    assert(!scope->_drain_started &&
           "[M-173.0-R2] child_error[] grow-during-drain — torn-base risk, "
           "see §EXEC risk R2 in docs/plans/173.0-concurrency-runtime-substrate.md");
    /* [p-vela2 fix, №173/№243, 2026-08-02]: `child_lock` — same spinlock
     * shape as `slot_lock` (nova_scope_alloc_slot above, Plan 83.11 Ф.3.B).
     * The copy-then-swap below races against nova_fiber_report_child_
     * kinded (worker threads, for children spawned EARLIER whose bodies
     * already finished while THIS thread is still spawning later ones):
     * without this lock a worker's plain read of `parent->child_error`
     * can fetch the about-to-be-orphaned old pointer a moment before this
     * function's copy+swap, and its write into `old[slot]` is then never
     * seen again by anyone reading the (now current) new array — see the
     * NovaFiberQueue.child_lock field doc for the full mechanism (this was
     * root-caused via state-dump as the actual #173/#243 event-loss bug;
     * the R2 tripwire assert just above only proves grow-during-DRAIN is
     * unreachable — it says nothing about grow-during-SPAWN racing a
     * concurrent completion, which is the real hazard closed here). */
    int _cl_exp = 0;
    while (!__atomic_compare_exchange_n(
                &scope->child_lock, &_cl_exp, 1,
                false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        _cl_exp = 0;
    }
    int cap = scope->child_capacity > 0 ? scope->child_capacity : NOVA_SCOPE_INITIAL_CAP;
    while (cap < new_cap) cap *= 2;
    NovaChildError* new_err = (NovaChildError*)nova_alloc(sizeof(NovaChildError) * (size_t)cap);
    void**          new_ctx = (void**)nova_alloc(sizeof(void*) * (size_t)cap);
    if (scope->child_error) {
        for (int i = 0; i < scope->child_count; i++) {
            new_err[i] = scope->child_error[i];
            new_ctx[i] = scope->child_ctx[i];
        }
        /* child_error's and child_ctx's old arrays are both regular
         * GC-collectable now — no manual free (GC reclaims once
         * unreachable, same as every other nova_scope_grow-style array). */
    }
    for (int i = scope->child_count; i < cap; i++) {
        new_err[i].msg = NULL;
        new_err[i].kind = NOVA_THROW_USER;
        new_err[i].reason = NULL;
        new_err[i].payload = NULL;
        new_err[i].tid = 0;
        nova_abool_init(&new_err[i].published, false);  /* Plan 173.2 */
        new_err[i].decided = false;                      /* Plan 173.2 */
        new_ctx[i] = NULL;
    }
    scope->child_error    = new_err;
    scope->child_ctx      = new_ctx;
    scope->child_capacity = cap;
    __atomic_store_n(&scope->child_lock, 0, __ATOMIC_RELEASE);
}

/* Plan 173.0 Ф.2/A2.2: allocate a fresh per-child retention slot for a
 * REMOTE (M:N) child, at spawn time, on the thread executing the `spawn`
 * statement. Not lock-protected — matches the established invariant of
 * nova_scope_pin_ctx just above (also non-atomic): spawn-time calls into a
 * given parent scope happen sequentially on one thread (D50 structured
 * concurrency — a spawned body has no handle to the parent's local scope
 * variable, so it cannot itself call spawn into it), so concurrent callers
 * of THIS function against the SAME scope do not occur in practice. */
static inline int nova_scope_alloc_child_slot(NovaFiberQueue* scope) {
    if (scope->child_count >= scope->child_capacity) {
        nova_scope_grow_children(scope, scope->child_count + 1);
    }
    int idx = scope->child_count++;
    scope->child_error[idx].msg = NULL;
    nova_abool_init(&scope->child_error[idx].published, false);  /* Plan 173.2 */
    scope->child_error[idx].decided = false;                      /* Plan 173.2 */
    scope->child_error[idx].escalated = false;                    /* D414 §1 агрегация */
    scope->child_ctx[idx] = NULL;
    return idx;
}

/* Plan 173.0 Ф.2/A2.4: read-API — collect all retained (non-empty) child
 * errors for this scope into caller-supplied `out` (capacity `cap`).
 * Returns the number written. Safe to call any time (empty slots simply
 * skipped) but the intended contract (§EXEC A2.4) is: call only after
 * `pending_remote == 0` has been observed (the existing acquire-load gate
 * already present at every nova_supervised_run_impl/drain_main_scope exit
 * path) — that established happens-before is what makes the plain (non-
 * atomic) `child_error[]` writes below visible here. */
static inline int nova_scope_collect_child_errors(NovaFiberQueue* scope,
                                                    NovaChildError* out,
                                                    int cap) {
    if (!scope || !scope->child_error) return 0;
    int n = 0;
    for (int i = 0; i < scope->child_count && n < cap; i++) {
        if (scope->child_error[i].msg != NULL) {
            out[n++] = scope->child_error[i];
        }
    }
    return n;
}

/* ---- D75 (revised, Plan 47): CancelToken — caller-owned cancellation handle ----
 *
 * Модель: токен — caller-owned значение, создаётся `CancelToken.new()`,
 * живёт сколько нужно вызывающему коду. `supervised(cancel: tok)` при входе
 * ПРИВЯЗЫВАЕТ токен к scope'у (`bind`), при выходе — ОТВЯЗЫВАЕТ (`unbind`).
 * Токен переживает scope: `cancel()` на отвязанном / завершённом scope'е —
 * безвредный no-op (только записывает intent в сам токен).
 *
 * Поля:
 *  - cancel_requested — intent-флаг: был ли вызван cancel() на этом токене.
 *    Сохраняется навсегда (kill-switch остаётся flipped). `is_cancelled()`
 *    читает именно его — токен это first-class handle, ответ не зависит от
 *    того, привязан ли он сейчас.
 *  - bound_scope — живой scope, к которому токен сейчас привязан, или NULL.
 *    Bind-check: повторный bind при non-NULL → runtime panic.
 *  - linked[] — динамический список токенов-каскадов: при cancel() этого
 *    токена каскадно отменяются они. Растёт геометрически; GC-managed
 *    (nova_alloc), чтобы хранимые указатели не давали GC собрать цели. */
/* [221.1 #2050] one per-slot record of an owner scope's pre-cancel latch
 * (see `pre_cancels` in NovaFiberQueue). `count` is plain: it is only ever
 * read or written under the owner scope's `pre_cancel_lock`. Records are
 * appended, never removed, so a slot's record keeps a stable address. */
typedef struct NovaPreCancel {
    NovaFiberQueue* sources;
    int slot;
    int count;
    /* [221.1 №2060] interrupts the deadline timer of a timed `supervised`
     * block delivered to this slot (nova_sched.h,
     * `nova_sched_arm_deadline_interrupt`). A running count, not a latch. */
    int dl;
    /* [221.1 №2184] the `supervised(deadline:/timeout:)` block whose early
     * timer is armed on this slot right now (a NovaEarlyDl*; NULL when the
     * owner runs no timed block). Pushed at arm, popped at disarm -- nested
     * timed blocks of one owner keep a stack through NovaEarlyDl.saved_block.
     * Unlike `dl`, it IS a latch: `fired` stays set until the block exits,
     * so a deadline that found the owner BETWEEN two waits of the block is
     * still honoured by the block's next wait. */
    void* dl_block;
} NovaPreCancel;

/* Plan 65 Ф.10: resource cleanup callback registered against a CancelToken.
 * Invoked from nova_cancel_token_cancel_reason. Callback receives the
 * resource handle (e.g. NovaAfterState* for a close_after timer) and is
 * responsible for stopping/closing the underlying OS resource.
 *
 * Idempotent: caller MUST tolerate being called twice (one cancel may race
 * with the resource's own natural completion path). */
typedef void (*NovaCancelResourceCb)(void* handle);

typedef struct NovaRequestWait {
    struct NovaRequestWait *next, **link;
    void (*notify)(struct NovaRequestWait*);
} NovaRequestWait;

typedef struct NovaCancelToken {
    NovaRequestWait* request_waiters; /* stack nodes protected by _cancel_lock */
    struct NovaCancelToken* sources[2]; /* keep weakly subscribed merge inputs live */
    /* Plan 83.4.3/B5: atomic intent-flag — cancel() пишет (любой поток),
     * is_cancelled() читает. ACQUIRE-load + RELEASE-store. */
    nova_atomic_bool          cancel_requested;
    NovaFiberQueue*           bound_scope;       /* live scope, либо NULL */
    struct NovaCancelToken**  linked;            /* cascade children (GC array) */
    int                       linked_count;
    int                       linked_cap;
    /* Plan 49 Ф.1: typed reason — box'нутый T (caller-owned, переживает
     * scope). Для CancelToken[str] указывает на nova_str с сообщением
     * (default "cancelled" если cancel() без arg). NULL когда cancel()
     * ещё не вызван. */
    void*                     reason_ptr;
    nova_bool                 has_reason;        /* true ↔ cancel() уже сработал */
    /* Plan 49 Ф.6 cross-type cascade: per-link converter B→A (NULL =
     * same-type pass-through). Parallel array к linked[], same length.
     * Lazy-allocated (NULL пока ни одного cross-type cascade'а).
     * Converter signature: `void* (B-reason) → void* (A-reason boxed)` —
     * codegen эмитит wrapper который unbox'ит B, вызывает A.from(b),
     * box'ит A. */
    void*                  (**linked_converters)(void*);
    /* Plan 65 Ф.10: cancel-aware resource list (timers, file handles, etc).
     * При cancel() — каждый callback вызывается с соответствующим handle.
     * Используется ChanReader.close_after timers для cleanup без firing.
     *
     * Параллельные arrays — растут вместе. NULL handle/cb skip'аются (lazy
     * de-registration mark). GC-managed (nova_alloc). */
    void**                    cleanup_handles;
    NovaCancelResourceCb*     cleanup_cbs;
    int                       cleanup_count;
    int                       cleanup_cap;
    /* The one primitive of the cancel side of the token (registry 221.1,
     * park core): cancel() claims the cancellation under it against other
     * cancels, and register_resource() appends under it against a cancel
     * that is already running its callbacks. It also owns the binding:
     * `bound_scope` is read and written under it by the bind, the unbind
     * and the cancel's delivery (registry 221.1, the cancel racing the
     * scope's exit). Initialized by nova_cancel_token_new; never destroyed
     * (the token is GC-managed). */
    nova_mutex_t              _cancel_lock;
} NovaCancelToken;

/* Аллокация GC-managed токена. nova_alloc zero-инициализирует — все поля
 * 0/NULL/false, токен сразу валиден (unbound, не-cancelled, без каскадов). */
/* ✅ SUPERSEDED V1 hypothesis (Plan 83.11 [M-83.11-cancel-token-bound-race-2k], 2026-06-05):
 * V1 пытался делать uncollectable allocation самого NovaCancelToken. Под
 * high fiber count (≥2k spawns в supervised(cancel:) scope) ctx_pins[]-based
 * GC root protection (Plan 83.11 §11.6) казалось insufficient — Boehm GC
 * reclaims token while it's still в use, then memory is reallocated for new
 * SpawnCtx struct whose write at offset 8 (_nova_worker_slot) overlaps
 * с token->bound_scope offset → panic "token already bound to a live
 * scope" on bind.
 *
 * РЕЗОЛЮЦИЯ V2/V3 (2026-06-08): корень был не в токене, а в ctx_pins[]
 * array, который сам аллоцировался через nova_alloc и терял root coverage
 * под GC pressure. Fix перенесён туда (nova_scope_pin_ctx →
 * nova_alloc_uncollectable для ctx_pins[]); токен снова collectable
 * (nova_alloc). 30/30 @10k. Followup [M-83.11-cancel-token-explicit-cleanup]
 * для explicit dispose API остаётся отдельным P2-вопросом.
 *
 * Root cause hypothesis (исторический V1): Plan 83.11 §11.6 ctx_pins[]-pin
 * works in the pin-time window but Boehm conservative scanner может потерять
 * root под heavy GC pressure (frequent collections triggered by 2k+ spawn
 * allocations + ctx GC churn). Same defensive pattern as Plan 83.4.5.8
 * SpawnCtx uncollectable. */
static inline NovaCancelToken* nova_cancel_token_new(void) {
    /* ✅ RESOLVED V2/V3 (Plan 83.11 §11.6, 2026-06-08) [M-83.11-cancel-token-bound-race-2k]:
     * race устранена переносом GC-root protection на ctx_pins[] array
     * (nova_alloc_uncollectable, см. nova_scope_pin_ctx выше) — 30/30 @10k.
     * Токен сам остаётся collectable (nova_alloc): ctx_pins[] держит его
     * живым, отдельный uncollectable per-token больше не нужен. */
    NovaCancelToken* t = (NovaCancelToken*)nova_alloc(sizeof(NovaCancelToken));
    nova_mutex_init(&t->_cancel_lock);
    return t;
}

/* Привязать токен к scope'у (вызывается emit_supervised при входе).
 * Bind-check: токен уже привязан к живому scope'у → runtime panic.
 * Если cancel() уже был вызван до bind'а — отмена немедленно
 * пробрасывается в свежепривязанный scope.
 *
 * The binding (`bound_scope` and the scope's `bound_token`) is written
 * under the token's lock -- see nova_cancel_token_cancel_reason. The lock
 * is taken before the bind-check, so the check and the store are one
 * step against another bind of the same token. */
static inline void nova_cancel_token_bind(NovaCancelToken* t, NovaFiberQueue* q) {
    if (!t || !q) return;
    nova_mutex_lock(&t->_cancel_lock);
    if (t->bound_scope != NULL) {
        nova_mutex_unlock(&t->_cancel_lock);
        fprintf(stderr, "nova: panic: token already bound to a live scope\n");
        /* №7745, вторая фикстура строки: НЕ abort(). Ошибка ПРОГРАММЫ
         * (D75: один токен нельзя привязать к двум ЖИВЫМ scopeам) уже
         * диагностирована строкой выше, а abort() добавляет к ней только core
         * на ВСЁ адресное пространство — а арена файберов резервирует десятки
         * гигабайт. Замерено: фикстура standalone/supervised_cancel_double_bind
         * выходила за таймаут 64с, сидя в do_exit. Канон — №7436: ошибка
         * программы есть УПРАВЛЯЕМЫЙ выход, и обычная паника так и завершается.
         * Класс шире этого сайта (53 abortа с напечатанной диагностикой
         * из 77) и заведён отдельной записью реестра.
         *
         * `_exit`, А НЕ `nova_exit_program_error()`, и это ЗАМЕР, а не осторожность:
         * канонический выход зовёт `exit()`, тот гоняет atexit — а мы внутри
         * ЖИВОГО пула воркеров. Проба с `nova_exit_program_error()` дала ТАЙМАУТ
         * НА WINDOWS (62с) там, где до правки было зелёно, — то есть поменяла
         * одно зависание на другое. Код выхода тот же, 101. */
        fflush(stdout);
        fflush(stderr);
        _exit(101);
    }
    t->bound_scope = q;
    /* Plan 65 Ф.10: reverse-pointer for resource cancel-registration lookup. */
    q->bound_token = (void*)t;
    /* cancel-before-bind: pending intent пробрасывается в новый scope.
     * Plan 49 Ф.2: reason тоже копируется чтобы nova_fiber_yield увидел
     * её при throw'е CANCEL.
     *
     * Plan 83.11 [M-83.11-nested-supervised-cascade-drain-hang] fix
     * (2026-06-05): полная пропагация cancel'а. Pre-fix только
     * nova_sched_cancel_all_pending вызывался — но для armed M:N workers
     * fibers parked в worker scopes (не supervised), и armed sleeps
     * через driver — нужны те же пути что и в nova_cancel_token_cancel_reason:
     * nova_scope_cancel_wake_all (ASYNC slots) + nova_runtime_cancel_worker_fibers
     * (worker-parked fibers с parent_scope==q) + _nova_cancel_via_driver
     * (armed timers через driver). Без них cascade-cancel (outer fires
     * cancel BEFORE outer.bind, cascade to inner_tok hits its scope, но
     * outer.bind LATER только частично пропагирует) leaves outer's worker
     * fibers parked → supervised_run hangs до watchdog timeout. */
    if (nova_abool_load(&t->cancel_requested)) {
        /* Reason first, flag second (registry 221.1, park core). The flag
         * is what a fiber reads (acquire) to learn that it is cancelled;
         * the reason is a plain word it reads after the flag. Published in
         * the other order, a fiber that read the flag between the two
         * stores -- from its own thread, in a park predicate or a suspend
         * check -- threw CANCEL with an empty reason. The release store of
         * the flag carries the reason to every acquire that sees it. */
        q->cancel_reason_ptr = t->reason_ptr;
        nova_abool_store(&q->cancel_requested, true);
        nova_sched_cancel_all_pending(q);
        nova_scope_cancel_wake_all(q);
        {
            nova_runtime_cancel_worker_fibers(q);
        }
        _nova_cancel_via_driver(q);
        /* [221.1 #2050] This branch delivers the stored request while the
         * body has not run a single statement yet, so there is NEVER an op
         * parked on the owner's slot for it to interrupt — the whole
         * delivery is a broadcast to zero listeners unless it is latched.
         * Same arm as nova_scope_deliver_cancel, for the same
         * nova_sched_register_pending to find at the body's first wait. */
        nova_scope_arm_pre_cancel(q);
    }
    nova_mutex_unlock(&t->_cancel_lock);
}

/* Отвязать токен от scope'а (вызывается emit_supervised на выходе, включая
 * throw-путь). Intent-флаг (cancel_requested) НЕ сбрасывается — токен
 * помнит, что был отменён.
 *
 * Under the token's lock, like the bind and the cancel (registry 221.1,
 * the cancel racing the scope's exit). The scope's frame is taken apart
 * right after this returns, so the unbinding is the last point at which
 * a cancel may still find the scope: a canceller that holds the lock is
 * delivering into it, and this call waits (a plain mutex, bounded by that
 * delivery) until it is through. */
static inline void nova_cancel_token_unbind(NovaCancelToken* t) {
    if (!t) return;
    nova_mutex_lock(&t->_cancel_lock);
    /* Plan 65 Ф.10: clear reverse-pointer too. */
    if (t->bound_scope) {
        t->bound_scope->bound_token = NULL;
        /* [221.1 #2050] the scope is over: take its deliveries back from
         * the owner's latch, or every LATER wait of the same coroutine
         * (outside this block) would be interrupted as well. This is the
         * only exit that runs when the body itself throws (the codegen'd
         * body guard unbinds, then re-throws past
         * nova_supervised_run_impl); that path therefore releases here,
         * the normal one in nova_supervised_run_impl. Idempotent. */
        nova_scope_release_pre_cancel(t->bound_scope);
        t->bound_scope = NULL;
    }
    nova_mutex_unlock(&t->_cancel_lock);
}

/* Plan 65 Ф.10: register cancel-aware resource. Returns slot index for
 * later unregister (>= 0), or -1 on failure. Idempotent only at the
 * caller's discretion (re-register with same handle creates a 2nd slot).
 *
 * Если token уже cancelled — cb вызывается immediately и регистрация
 * skip'ается (handle бесполезно держать в списке для уже-cancelled token'а).
 * Slot index в этом случае возвращается == -1.
 *
 * Growth strategy: геометрический (×2), GC-managed массивы. */
static inline int nova_cancel_token_register_resource(NovaCancelToken* t,
                                                      void* handle,
                                                      NovaCancelResourceCb cb) {
    if (!t || !cb || !handle) return -1;
    /* Appended under the token's lock: a cancel that already passed its
     * flag check must not run its callbacks over a list this registration
     * is still writing, and this registration must not land in a list the
     * cancel has already detached. Either the registration is in the list
     * before the cancel takes the lock, or it finds the token cancelled
     * and runs its callback itself. */
    nova_mutex_lock(&t->_cancel_lock);
    if (nova_abool_load(&t->cancel_requested)) {
        /* Late registration: token уже cancelled — выполняем cleanup
         * сразу, не записываем в список. Outside the lock: the callback
         * may touch the token. */
        nova_mutex_unlock(&t->_cancel_lock);
        cb(handle);
        return -1;
    }
    if (t->cleanup_count >= t->cleanup_cap) {
        int new_cap = t->cleanup_cap > 0 ? t->cleanup_cap * 2 : 4;
        void** new_handles = (void**)nova_alloc(sizeof(void*) * new_cap);
        NovaCancelResourceCb* new_cbs = (NovaCancelResourceCb*)nova_alloc(sizeof(NovaCancelResourceCb) * new_cap);
        for (int i = 0; i < t->cleanup_count; i++) {
            new_handles[i] = t->cleanup_handles[i];
            new_cbs[i]     = t->cleanup_cbs[i];
        }
        for (int i = t->cleanup_count; i < new_cap; i++) {
            new_handles[i] = NULL;
            new_cbs[i]     = NULL;
        }
        t->cleanup_handles = new_handles;
        t->cleanup_cbs     = new_cbs;
        t->cleanup_cap     = new_cap;
    }
    int slot = t->cleanup_count++;
    t->cleanup_handles[slot] = handle;
    t->cleanup_cbs[slot]     = cb;
    nova_mutex_unlock(&t->_cancel_lock);
    return slot;
}

/* Plan 65 Ф.10: unregister cancel resource (timer fired naturally, etc).
 * Idempotent — slot может быть уже -1 или соответствовать уже-cleared entry. */
static inline void nova_cancel_token_unregister_resource(NovaCancelToken* t, int slot) {
    if (!t || slot < 0) return;
    nova_mutex_lock(&t->_cancel_lock);
    if (slot >= t->cleanup_count) {
        nova_mutex_unlock(&t->_cancel_lock);
        return;
    }
    t->cleanup_handles[slot] = NULL;
    t->cleanup_cbs[slot]     = NULL;
    nova_mutex_unlock(&t->_cancel_lock);
}

/* Forward decl — full definition further down (Plan 174/D349 section).
 * Needed here because nova_cancel_token_cancel_reason (below) now calls it
 * for its bound_scope branch (Plan 221.1 №165 dedup — see that call site). */
static inline void nova_scope_deliver_cancel(NovaFiberQueue* q, void* reason_ptr);
/* Vela В5: THE cancel request of a scope -- the one entry (cause says who
 * asks); nova_scope_deliver_cancel is its token-bound form. */
typedef enum {
    NOVA_CANCEL_CAUSE_TOKEN = 0,       /* a bound cancel token was cancelled */
    NOVA_CANCEL_CAUSE_DEADLINE,        /* the scope's own timeout:/deadline: */
    NOVA_CANCEL_CAUSE_ORPHAN_STOP,     /* the pre-exit drain's stop of a detached scope */
    NOVA_CANCEL_CAUSE_ANCESTOR,        /* an enclosing scope is cancelled */
} NovaCancelCause;
static inline void nova_scope_cancel_request(NovaFiberQueue* q, void* reason_ptr,
                                             NovaCancelCause cause);
/* Test door of the park core (nova_sched.h): defined below, called by
 * nova_cancel_token_cancel_reason (point 5). */
static inline void _nova_test_park_door(int point, NovaFiberQueue* scope,
                                        int slot, mco_coro* co);

/* Запросить отмену с типизированной причиной (Plan 49 Ф.1). `reason_ptr` —
 * box'нутый T (caller-owned). NULL допустим (отмена без структурированной
 * причины). Idempotent: повторный cancel сохраняет ПЕРВУЮ причину
 * (first-cancel-wins) — как в Go context.Cause. */
static inline void nova_cancel_token_cancel_reason(NovaCancelToken* t, void* reason_ptr) {
    if (!t) return;
    /* First-cancel-wins is decided under the token's lock, not by a
     * load-then-store (registry 221.1, park core): two cancels that both
     * read "not cancelled" used to overwrite each other's reason and run
     * the resource callbacks twice. The winner publishes the reason and
     * then the flag (the flag's release store carries the reason to every
     * acquire that sees it), and detaches the resource list in the same
     * critical section -- a registration that appended under the lock is
     * in it, one that comes later finds the flag and runs its own
     * callback. */
    nova_mutex_lock(&t->_cancel_lock);
    if (nova_abool_load(&t->cancel_requested)) {
        nova_mutex_unlock(&t->_cancel_lock);
        return;  /* idempotent — first-cancel-wins */
    }
    t->reason_ptr = reason_ptr;
    t->has_reason = true;
    void**               cb_handles = t->cleanup_handles;
    NovaCancelResourceCb* cb_cbs    = t->cleanup_cbs;
    int                  cb_count   = t->cleanup_count;
    t->cleanup_handles = NULL;
    t->cleanup_cbs     = NULL;
    t->cleanup_count   = 0;
    t->cleanup_cap     = 0;
    nova_abool_store(&t->cancel_requested, true);
    for (NovaRequestWait* w = t->request_waiters; w; w = w->next) w->notify(w);
    nova_mutex_unlock(&t->_cancel_lock);
    /* Plan 65 Ф.10: invoke registered cancel-resource cleanup callbacks
     * (timers, FDs, etc.) BEFORE waking parked fibers — так resource
     * shutdown viewable как atomic с cancel propagation. Outside the
     * lock: a callback may register or unregister on this token. The list
     * is detached, so an unregister from a callback finds no slot: a
     * no-op. */
    for (int i = 0; i < cb_count; i++) {
        if (cb_cbs[i] && cb_handles[i]) cb_cbs[i](cb_handles[i]);
    }
    /* The scope is taken under the same lock as the bind and the unbind
     * (registry 221.1, the cancel racing the scope's exit; rule В5). The
     * pointer used to be read without synchronization: a cancel that won
     * the claim, then lost a few microseconds to the owner, held a pointer
     * to a frame the owner was taking apart, and delivered into it --
     * `nova_scope_deliver_cancel` walks the scope's slots and its
     * scheduler state while `nova_supervised_run_impl` drops that state
     * and returns. SIGSEGV and hangs on a tree with no sync primitive
     * (hunter report 2026-12-08-w6-mech, probes cancel-vs-scope-exit and
     * cancel-vs-handoff-segv). Now the two are serialized: the canceller
     * holds the lock from before the read until the delivery is through,
     * and the owner's unbind -- the last step before the frame goes --
     * waits for it. So the scope found here is whole for as long as the
     * lock is held, and it carries this token: `bound_token` is written
     * only by the bind and the unbind, under the same lock. The
     * `bound_token == t` guard of [221.1 #2050] is thereby the lock
     * itself. The resource callbacks and the cascade run outside, as
     * before: a callback may touch the token. */
    nova_mutex_lock(&t->_cancel_lock);
    /* Test door (point 5): the canceller stops here, between its claim
     * and its read of the token's scope -- with the lock held. Inert
     * unless a fixture armed it. */
    _nova_test_park_door(NOVA_TEST_PARK_DOOR_TOKEN_CANCEL, _nova_active_scope,
                         _nova_active_slot, mco_running());
    if (t->bound_scope) {
        /* Plan 221.1 №165: this used to be five separate calls duplicating
         * nova_scope_deliver_cancel's own body verbatim (cancel_requested
         * store + reason + nova_sched_cancel_all_pending +
         * nova_scope_cancel_wake_all + nova_runtime_cancel_worker_fibers +
         * _nova_cancel_via_driver, same order) — a maintenance hazard that
         * almost hid this window's fix: the targeted single-slot wake for a
         * direct (non-`spawn`) body blocking op (owner_scope/owner_slot,
         * nova_sched_cancel_pending_slot) was added to
         * nova_scope_deliver_cancel ONLY, and `tok.cancel()` — the exact
         * form of the confirmed live bug (`supervised(cancel: tok) { …
         * accept() … }`) — went through THIS duplicate path, never
         * reaching it. Collapsed to a single call: same five actions, same
         * order, byte-identical behaviour, plus the new one now reached
         * from every cancel-delivery site instead of just the scope-
         * deadline one. */
        nova_scope_deliver_cancel(t->bound_scope, reason_ptr);
    }
    nova_mutex_unlock(&t->_cancel_lock);
    /* Каскад: отменяем все linked-токены (kill-switch composition).
     * Plan 49 Ф.6 cross-type: если для link есть converter — применяем
     * `converter(reason_ptr)` чтобы child получил correctly-typed reason
     * (B → A через `A.from(B)` wrapper'ом). NULL converter = same-type
     * pass-through (existing behavior).
     * Реализация безопасна даже когда linked_converters == NULL —
     * проверка на каждой итерации (cross-type не активирован → array NULL). */
    for (int i = 0; i < t->linked_count; i++) {
        NovaCancelToken* other = t->linked[i];
        if (!other) continue;
        void* converted_reason = reason_ptr;
        if (t->linked_converters && t->linked_converters[i] && reason_ptr) {
            converted_reason = t->linked_converters[i](reason_ptr);
        }
        nova_cancel_token_cancel_reason(other, converted_reason);
    }
}

/* Backward-compatible wrapper: cancel без явной причины. Plan 49 Ф.1:
 * default reason — NULL (caller-сайт codegen передаёт `"cancelled"` для
 * CancelToken[str] чтобы reason() возвращал Some, а не None). */
static inline void nova_cancel_token_cancel(NovaCancelToken* t) {
    nova_cancel_token_cancel_reason(t, NULL);
}

/* Чтение intent-флага без yield. Не throws. Отражает «был ли вызван
 * cancel() на этом токене» — независимо от bind-состояния. */
static inline nova_bool nova_cancel_token_is_cancelled(NovaCancelToken* t) {
    if (!t) return false;
    return nova_abool_load(&t->cancel_requested);
}

/* Plan 49 Ф.1: возвращает box'нутую причину отмены или NULL если отмена
 * ещё не вызвана / была без reason. Caller'у вернётся `Option[T]` на
 * Nova-уровне (NULL → None, иначе Some). */
static inline void* nova_cancel_token_reason(NovaCancelToken* t) {
    if (!t) return NULL;
    if (!t->has_reason) return NULL;
    return t->reason_ptr;
}

/* Plan 49 Ф.1: проверка наличия reason — нужна codegen'у чтобы решить
 * между None и Some(deref(reason_ptr)). Отделена от is_cancelled потому
 * что cancel может быть вызван с NULL reason (отмена без причины). */
static inline nova_bool nova_cancel_token_has_reason(NovaCancelToken* t) {
    if (!t) return false;
    return t->has_reason && t->reason_ptr != NULL;
}

/* Plan 49 Ф.1: typed-getter для CancelToken[str] — возвращает Option[str].
 * `reason_ptr` хранит box'нутый nova_str (caller-side boxed на cancel-site).
 * Codegen дергает эту функцию для `tok.reason()` когда T=str (default). */
static inline NovaOpt_nova_str nova_cancel_token_reason_str(NovaCancelToken* t) {
    NovaOpt_nova_str r;
    if (!t || !t->has_reason || t->reason_ptr == NULL) {
        r.tag = NOVA_TAG_Option_None;
        r.value = nova_str_of(0, 0);
        return r;
    }
    r.tag = NOVA_TAG_Option_Some;
    r.value = *(nova_str*)t->reason_ptr;
    return r;
}

/* Plan 49 Ф.6 P0 fix: raw void* reason getter для per-T un-box.
 * Codegen для `tok.reason()` где T≠str эмитит ternary:
 *   nova_cancel_token_has_reason(tok)
 *     ? (NovaOpt_T){.tag=Some, .value=*(T*)nova_cancel_token_reason_raw(tok)}
 *     : (NovaOpt_T){.tag=None}
 * Возвращает NULL когда отмены не было или reason_ptr NULL —
 * caller использует has_reason() как guard. */
static inline void* nova_cancel_token_reason_raw(NovaCancelToken* t) {
    if (!t || !t->has_reason) return NULL;
    return t->reason_ptr;
}

/* Plan 49 Ф.1: helper — alloc copy of nova_str on GC heap so reason
 * outlives the caller's stack frame. Used by codegen для `tok.cancel(reason)`
 * когда T=str (default CancelToken). */
static inline void* nova_cancel_box_str(nova_str s) {
    nova_str* boxed = (nova_str*)nova_alloc(sizeof(nova_str));
    *boxed = s;
    return (void*)boxed;
}

/* Plan 49 Ф.6: generic box для CancelToken[T] где T ≠ str — memcpy
 * произвольного size'а в GC-heap, возврат void*. Codegen эмитит
 * через compound literal: `nova_cancel_box_copy_raw(&((T){val}), sizeof(T))`.
 * Per-T un-box на стороне reason()-getter'а (см. emit_c.rs). */
static inline void* nova_cancel_box_copy_raw(const void* src, int64_t size) {
    void* boxed = nova_alloc((size_t)size);
    if (src && size > 0) {
        memcpy(boxed, src, (size_t)size);
    }
    return boxed;
}

/* Направленный каскад: Nova-уровень `child.cancelled_by(parent)` — когда
 * `parent.cancel()` сработает, `child` тоже будет отменён (но НЕ наоборот:
 * отмена течёт только вниз, parent → child). Реализация: `child`
 * добавляется в `parent->linked[]`. Динамический рост массива (GC-managed
 * copy). Если `parent` уже отменён — `child` отменяется немедленно.
 * Параметры названы tok/other по historical reasons — семантически
 * tok = child, other = parent. */
static inline void nova_cancel_token_bind_cascade(NovaCancelToken* tok,
                                                  NovaCancelToken* other) {
    if (!tok || !other) return;
    /* Serialize insertion with first publication. After publication the
     * source list is immutable. Never cascade under the source lock. */
    nova_mutex_lock(&other->_cancel_lock);
    if (nova_abool_load(&other->cancel_requested)) {
        void* reason = other->reason_ptr;
        nova_mutex_unlock(&other->_cancel_lock);
        nova_cancel_token_cancel_reason(tok, reason);
        return;
    }
    if (other->linked_count >= other->linked_cap) {
        int new_cap = other->linked_cap > 0 ? other->linked_cap * 2 : 4;
        NovaCancelToken** grown = (NovaCancelToken**)nova_alloc(
            (size_t)new_cap * sizeof(NovaCancelToken*));
        for (int i = 0; i < other->linked_count; i++) {
            grown[i] = other->linked[i];
        }
        other->linked = grown;
        other->linked_cap = new_cap;
        /* Также вырастить linked_converters parallel array (lazy alloc). */
        if (other->linked_converters) {
            void* (**grown_conv)(void*) = (void* (**)(void*))nova_alloc(
                (size_t)new_cap * sizeof(void* (*)(void*)));
            for (int i = 0; i < other->linked_count; i++) {
                grown_conv[i] = other->linked_converters[i];
            }
            other->linked_converters = grown_conv;
        }
    }
    other->linked[other->linked_count] = tok;
    /* same-type cascade: converter NULL. Parallel array NULL'ит entry
     * автоматически если linked_converters NULL — иначе явный NULL. */
    if (other->linked_converters) {
        other->linked_converters[other->linked_count] = NULL;
    }
    other->linked_count++;
    nova_mutex_unlock(&other->_cancel_lock);
}

/* Plan 49 Ф.6 cross-type cascade: `child.cancelled_by(parent)` где типы
 * причин разные. `converter` — codegen-generated wrapper:
 *   void* my_from_B_to_A(void* b_reason_ptr) {
 *       B b = *(B*)b_reason_ptr;
 *       A a = nova_fn_A_from_B(b);
 *       A* boxed = (A*)nova_alloc(sizeof(A));
 *       *boxed = a;
 *       return (void*)boxed;
 *   }
 * При cancel parent — для этого link runtime применяет converter перед
 * cancel(child). Безопасно даже если ни одного cross-type нет —
 * linked_converters остаётся NULL (lazy). */
static inline void nova_cancel_token_bind_cascade_typed(
    NovaCancelToken* tok,
    NovaCancelToken* other,
    void* (*converter)(void*))
{
    if (!tok || !other) return;
    /* Serialize insertion with first publication. After publication the
     * source list is immutable. Never cascade under the source lock. */
    nova_mutex_lock(&other->_cancel_lock);
    if (nova_abool_load(&other->cancel_requested)) {
        void* reason = other->reason_ptr;
        nova_mutex_unlock(&other->_cancel_lock);
        if (converter && reason) reason = converter(reason);
        nova_cancel_token_cancel_reason(tok, reason);
        return;
    }
    /* Grow linked[] + linked_converters[] параллельно. */
    if (other->linked_count >= other->linked_cap) {
        int new_cap = other->linked_cap > 0 ? other->linked_cap * 2 : 4;
        NovaCancelToken** grown = (NovaCancelToken**)nova_alloc(
            (size_t)new_cap * sizeof(NovaCancelToken*));
        for (int i = 0; i < other->linked_count; i++) {
            grown[i] = other->linked[i];
        }
        other->linked = grown;
        void* (**grown_conv)(void*) = (void* (**)(void*))nova_alloc(
            (size_t)new_cap * sizeof(void* (*)(void*)));
        for (int i = 0; i < other->linked_count; i++) {
            grown_conv[i] = other->linked_converters
                ? other->linked_converters[i] : NULL;
        }
        other->linked_converters = grown_conv;
        other->linked_cap = new_cap;
    } else if (!other->linked_converters) {
        /* First cross-type link — lazy-alloc converter array, NULL-fill
         * existing entries (those были same-type). */
        void* (**conv)(void*) = (void* (**)(void*))nova_alloc(
            (size_t)other->linked_cap * sizeof(void* (*)(void*)));
        for (int i = 0; i < other->linked_count; i++) conv[i] = NULL;
        other->linked_converters = conv;
    }
    other->linked[other->linked_count] = tok;
    other->linked_converters[other->linked_count] = converter;
    other->linked_count++;
    nova_mutex_unlock(&other->_cancel_lock);
}

/* Plan 49 P3: `tok = tok1.merge(tok2)` — композиция токенов. Возвращает
 * новый CancelToken который cancelled когда ЛЮБОЙ из источников cancelled.
 * Реализация: создать new token, bind его cascade'м с tok1 И tok2.
 * Любой из них при cancel() пробросит cancel на merged.
 *
 * Семантика first-cancel-wins для reason'а — тот источник кто отменился
 * первым, его reason оказывается в merged.reason() (cancel_reason
 * idempotent → second-cancel no-op).
 *
 * Превосходит индустрию:
 *   - Go: context.WithCancel(parent) cascade parent → child, но НЕТ
 *     general merge нескольких источников; нужно вручную select-loop.
 *   - TS: AbortSignal.any([...]) — TC39 stage 3, но reason: any.
 *   - Rust: tokio_util::sync::CancellationToken.child_token() — child
 *     cancelled когда parent cancelled, но опять no general merge of N.
 *
 * Same-type only в V1 (merged: CancelToken[T] где T = T1 = T2).
 * Cross-type merge — V2 (требует converter pair). */
static inline NovaCancelToken* nova_cancel_token_merge2(
    NovaCancelToken* a, NovaCancelToken* b)
{
    NovaCancelToken* merged = nova_cancel_token_new();
    merged->sources[0] = a;
    merged->sources[1] = b;
    if (a) nova_cancel_token_bind_cascade(merged, a);
    if (b) nova_cancel_token_bind_cascade(merged, b);
    return merged;
}

/* Plan 44.5 Layer 5 fix: common base prefix for all generated SpawnCtx structs.
 * Worker loop (runtime.c _worker_main) accesses these via NovaSpawnCtxBase* cast
 * from mco_get_user_data(co). Codegen guarantees these are the FIRST five fields
 * in every SpawnCtx (before user captures). nova_alloc zero-inits all fields:
 *   _nova_parent_scope = NULL    → preamble sets per path (M:N vs single-thread)
 *   _nova_worker_slot  = 0       → preamble overwrites with real slot on first run
 *   _nova_saved_fail_top = NULL  → fiber starts with clean fail-stack (correct)
 *   _nova_saved_interrupt_top = NULL → same
 *   _nova_fiber_scope = NULL     → preamble sets to home worker scope (set once)
 * Worker saves/restores these around each mco_resume, isolating each fiber's
 * fail-frame chain so cross-fiber longjmp (crash) cannot happen.
 *
 * Work-stealing correctness (Plan 44.5 Layer 5 deadlock fix):
 * A fiber's slot lives in its HOME worker scope (_nova_fiber_scope), set once
 * in preamble. If the fiber is stolen by another worker, the stealing worker
 * restores _nova_active_scope = _nova_fiber_scope so channel ops capture the
 * correct (home) scope/slot. Without this, the channel waiter records the
 * wrong scope, nova_sched_wake finds scope->fibers[slot]=NULL, dispatch_ready
 * is never called, and the fiber hangs permanently (deadlock). */
/* Plan 83.4.5.7 (2026-05-23): atomic fiber state machine для защиты от
 * concurrent mco_resume race (Windows TIB swap conflict / POSIX context
 * corruption) на armed multi-worker runtime.
 *
 * Race scenario до этого fix'а:
 *   1. Fiber F parked на channel.recv (its node in the wait registry).
 *   2. Sender A: nova_goready(F) → the status CAS → dispatch_ready(co) →
 *      push F в worker deque.
 *   3. Concurrent cancel: a second wake of F → the status CAS fails (F is
 *      no longer DESC) → no second push. (Before: a stale read of the
 *      parked[] flag → dispatch_ready(co) → push F AGAIN.)
 *   4. Worker pops F twice → mco_resume(F) on two iterations → TIB swap
 *      conflict / fiber arena slot 0 corruption → access violation.
 *
 * Fix: per-fiber atomic state. Wake — CAS PARKED→IDLE; только winner
 * вызывает dispatch_ready (push в deque). Worker — CAS IDLE→RUNNING
 * перед mco_resume; CAS-loser SKIP'ает resume.
 *
 * Cross-runtime reference:
 *   - Go runtime/proc.go::casgstatus — CAS на g.atomicstatus.
 *   - tokio task/state.rs::transition_to_running — bit-packed atomic
 *     с RUNNING/NOTIFIED/JOIN_INTEREST/COMPLETE bits.
 *   - Kotlin JobSupport.state_ — atomic CAS на job states. */
#define NOVA_FIBER_STATE_IDLE    0  /* suspended, NOT in any deque/wake-queue */
#define NOVA_FIBER_STATE_RUNNING 1  /* mco_resume in-progress on some thread */
#define NOVA_FIBER_STATE_PARKED  2  /* park called; waiting for wake */
#define NOVA_FIBER_STATE_DEAD    3  /* mco_status==DEAD; never resume */

/* ─── The fiber's ONE status word (Vela В1; mn-coding-conventions §0.5, plan
 *     250; the model is Go's `g.atomicstatus` + `casgstatus` and Tokio's
 *     unpark token) ────────────────────────────────────────────────────────
 *
 * The word is `NovaSpawnCtxBase._nova_park_state`, reached by the fiber's
 * pointer (mco_get_user_data), zero-init = IDLE with no token. Every piece
 * of the fiber's wait/run state is IN this word; nothing else is consulted
 * to decide whether a fiber runs, waits or is woken:
 *
 *   bits 0..7  status:   NOVA_FIBER_STATE_* (IDLE / RUNNING / PARKED / DEAD)
 *                       plus NOVA_PARK_DESC -- PARKED and fully descheduled:
 *                       its worker saved the fiber's TLS, so a waker may
 *                       dispatch it from another thread.
 *   bit 8      token:    the wake token (Tokio `unpark` token). A waker that
 *                       finds the fiber RUNNING or merely PARKED (not yet
 *                       descheduled) cannot dispatch it; it leaves the token
 *                       instead, and the fiber consumes it itself.
 *
 * Transitions (who, and what makes the move legal):
 *   IDLE    → RUNNING   the resumer, by CAS (nova_resume_fiber): the single
 *                        door into mco_resume; the loser of the CAS does not
 *                        touch the fiber.
 *   RUNNING → PARKED    the fiber itself, at the top of nova_gopark.
 *   PARKED  → RUNNING   the fiber itself: its commit took a token that a
 *                        waker left before it got there -- ready before
 *                        park, no yield.
 *   PARKED  → DESC      the resuming worker, after mco_resume returned and
 *                        the fiber's TLS is saved: nobody woke it yet.
 *   PARKED  → IDLE      the resuming worker, same point, finding the token:
 *                        it dispatches the fiber itself.
 *   DESC    → READY_DEFERRED  a waker by CAS that holds a foreign lock
 *                        (nova_goready_deferred): it won, and owes the
 *                        dispatch to its own exit from under that lock.
 *   READY_DEFERRED → IDLE  the same waker after its unlock
 *                        (nova_goready_dispatch_pending), then it dispatches.
 *   DESC    → IDLE      a waker, by CAS (nova_goready): it won, it dispatches.
 *   DESC    stays      under a waker that lost the CAS above: idempotent.
 *   RUNNING → IDLE      the resumer, after a cooperative yield.
 *   RUNNING → DEAD      the resumer, the body ran to its end.
 *   token: set by a waker on RUNNING or PARKED, consumed by the word's own
 *          fiber (commit) or by the PARKED → IDLE dispatch; carried untouched
 *          by every status move that is not one of those.
 *
 * The park_state names below are VIEWS of the word (nova_park_state_load),
 * kept for the sites that reason in their terms: WAIT = PARKED without a
 * token, DISPATCHED = a token is pending (on PARKED: the worker dispatches;
 * the older code kept DISPATCHED after its dispatch as well -- that span is
 * now "IDLE in a deque", which the readers treat the same way), READY = a
 * token on a fiber that has not reached its park, DESC = descheduled.
 *
 * The legacy mirror word now stores an immutable owner generation.
 * Park transitions still use only _nova_park_state. */

#define NOVA_FIBER_STATE_IDLE    0  /* suspended, NOT in any deque/wake-queue */
#define NOVA_FIBER_STATE_RUNNING 1  /* mco_resume in-progress on some thread */
#define NOVA_FIBER_STATE_PARKED  2  /* park called; waiting for wake */
#define NOVA_FIBER_STATE_DEAD    3  /* mco_status==DEAD; never resume */
#define NOVA_PARK_DESC           4  /* parked AND fully descheduled */
/* Vela В2, deferred dispatch (Go runtime/sema.go: a sudog taken off the
 * queue under the semaphore's lock is readied only after the unlock). A
 * waker that holds a FOREIGN lock -- the primitive's own -- must not push
 * the woken fiber into a deque from under it: the fiber would be resumed
 * at once and turn back on the very lock its waker still holds. The wake
 * is won under the lock (DESC -> READY_DEFERRED); the fiber is awake but
 * in no queue, and no resumer may take it (the resume door opens from
 * IDLE only); the same waker completes the dispatch right after its
 * unlock (READY_DEFERRED -> IDLE + the dispatch tail). */
#define NOVA_FIBER_STATE_READY_DEFERRED 5  /* woken; the dispatch is owed */

#define NOVA_PARK_NIL        0
#define NOVA_PARK_WAIT       1
#define NOVA_PARK_READY      2
#define NOVA_PARK_DISPATCHED 3

#define NOVA_FW_STATUS_MASK  0x0FF
#define NOVA_FW_TOKEN        0x100

typedef struct {
    NovaFiberQueue*      _nova_parent_scope;
    /* Plan 173.0 Ф.2 (A2.2): index into _nova_parent_scope's child_error[]/
     * child_ctx[] retention arrays (nova_scope_alloc_child_slot), set by
     * nova_runtime_spawn_into BEFORE the remote push. -1 = not assigned
     * (single-thread/bootstrap spawn via nova_fiber_spawn_into, or the
     * orphan detach path — neither participates in Ф.2 retention).
     * MUST be mirrored in BOTH codegen SpawnCtx_N layouts (emit_c.rs
     * emit_spawn + emit_detach), immediately after _nova_parent_scope —
     * same FATAL-if-forgotten discipline as every other NovaSpawnCtxBase
     * field (see schedlink/_nova_park_state notes below). */
    int                  _nova_parent_slot;
    int                  _nova_worker_slot;
    NovaFailFrame*       _nova_saved_fail_top;
    NovaInterruptFrame*  _nova_saved_interrupt_top;
    /* Registry 221.1 №1988 (class): fiber-scoped handler context restored on
     * every resume (both point into the fiber's own stack). */
    NovaInterruptFrame*  _nova_saved_handler_iframe;
    NovaFinalizerStack*  _nova_saved_finalizer_stack;
    NovaFiberQueue*      _nova_fiber_scope;
    /* Plan 83.4.5.4 (2026-05-23): spawn-time TLS handler-snapshot capture
     * для inheritance в worker'е. Saved BEFORE nova_runtime_spawn_into на
     * parent-thread'е (TLS handlers видимы). Worker preamble adopts it в
     * fiber_effect_snapshot[slot]. NULL для single-thread spawn path
     * (nova_fiber_spawn_into сам save'ит). */
    NovaEffectSnapshot*  _nova_init_snapshot;
    /* ABI mirror name. Zero for migratable fibers, positive for local roots. */
    nova_atomic_int      _nova_fiber_state;
    /* Plan 83.6 (2026-05-24): allocation size — used by free path для
     * routing ctx обратно в P-local SpawnCtx pool. 0 means не из pool
     * (legacy nova_alloc fallback path). Codegen sets to sizeof(SpawnCtx_N)
     * на acquire. nova_spawn_pool_release derives size class из value. */
    size_t               _nova_pool_size;
    /* Plan 110.2.1.a (D188 R3): cancel-shield mask depth counter.
     * Incremented by nv_consume_enter_shield (ConsumeScope entry),
     * decremented by nv_consume_leave_shield (scope exit). When > 0,
     * cooperative cancel-check points (nova_fiber_yield, suspend entry)
     * defer the cancel-throw until count returns to 0. Atomic int because
     * decrement may happen on a different worker thread than increment
     * after migration (work-stealing M:N). zero-init via nova_alloc. */
    nova_atomic_int      _nova_cancel_mask_count;
    /* Plan 173 Ф.5 п.2 (D192-ретракт; ранее Plan 110.2.2.a): watchdog
     * deadline_ns. Армится nv_cleanup_watchdog_arm ТОЛЬКО на время
     * cleanup-вызова (now_ns + threshold_ms*1e6). Suspend entries compare
     * uv_hrtime() vs this value; if exceeded while mask > 0 —
     * ONE-SHOT stderr-варн «fiber stuck in cleanup» (НЕ прерывание;
     * cleanup добегает). 0 = not armed. */
    int64_t              _nova_cancel_deadline_ns;
    /* Vela В1: THE status word of the fiber (status + wake token; the table
     * is above, at NOVA_FIBER_STATE_IDLE). By-pointer via mco_get_user_data;
     * zero-init = IDLE, no token. Inserted BEFORE schedlink so schedlink
     * stays the LAST base field (Ф.1 invariant). MUST be mirrored in BOTH
     * codegen SpawnCtx_N layouts (emit_c.rs emit_spawn + emit_detach), before
     * schedlink — same FATAL as Ф.1a if forgotten. Accessed ONLY through the
     * nova_fiber_* / nova_park_state_* helpers below. */
    nova_atomic_int      _nova_park_state;
    /* Plan 83-go-cmn Ф.1: intrusive overflow link. Used ONLY while this fiber
     * lives on the global overflow queue (NovaGlobalRunq) after a
     * nova_runq_put_slow spill; NULL otherwise. Accessed via nova_co_schedlink.
     * MUST be mirrored in the codegen SpawnCtx_N layouts (emit_c.rs
     * emit_spawn / emit_parfor_drain_fiber + emit_detach) — else the overflow
     * write lands on a user-capture field. Zero-init by nova_alloc / pool
     * memset. */
    mco_coro*            schedlink;
    /* [221.1 №431 остаток — окно p431b] Fiber-exit anchor (NovaFiberAnchor,
     * effects.h) — points at a `jmp_buf` in THIS fiber's entry-function frame
     * while the fiber's body is running; NULL outside that window (before the
     * entry arms it, and again once the entry disarms it ahead of its
     * epilogue). `_nova_cancel_no_handler` (effects.c) longjmps here to retire
     * exactly this one fiber when a cancel arrives with no fail-frame left to
     * catch it, instead of ending the whole process. Followed only by
     * `_nova_select_pool` below (the LAST base field); both are mirrored by
     * `emit_spawn_ctx_anchor_field` in ALL THREE codegen SpawnCtx_N layouts
     * (emit_c.rs emit_spawn + emit_parfor_drain_fiber,
     * emit_detach/emit_detach.rs); same FATAL-if-forgotten discipline as
     * schedlink above (a missing mirror makes the runtime's anchor write
     * land on the first user-capture field). */
    NovaFiberAnchor*     _nova_fiber_anchor;
    /* Plan 244 Ф.2: per-fiber free list of `select` waiters of
     * std.concurrency.nvchan (a `NovaSelectPool`, channels.h), NULL until
     * the fiber first returns a waiter. One pointer, so a spawn that never
     * `select`s pays nothing for it; the block it names is allocated lazily.
     * The context is an uncollectable block, i.e. a scanned root, so the
     * waiters in the pool stay reachable. Lifecycle: zero on a fresh
     * context and on every reuse from the spawn-context pool
     * (`nova_spawn_pool_acquire` memsets a recycled buffer and sets the
     * field on a fresh one), dropped with the
     * context (`nova_spawn_pool_release` frees it) — the pool never moves
     * to another fiber. Accessed only through nova_fn_nvchan_pool_take /
     * _give. Mirrored by `emit_spawn_ctx_anchor_field` (after the anchor)
     * in all three codegen layouts — the same FATAL-if-forgotten rule as
     * the fields above. LAST base field. */
    void*                _nova_select_pool;
} NovaSpawnCtxBase;

typedef struct {
    uintptr_t slot;
    int generation;
    uint64_t wait;
} NovaOwnerTicket;

void nova_owner_enter(NovaSpawnCtxBase *root, bool main_thread);
void nova_owner_leave(void);
int nova_owner_reserve(bool main_thread);
void nova_pin_current(bool constructing);
void nova_pin_cleaned(void);
NovaFailFrame *nova_pin_begin(void);
static inline void nova_pin_commit(NovaFailFrame *frame) {
    if (frame) --frame->pending_pins;
}
typedef void (*NovaSlotFn)(void *);
void *nova_thread_slot(const void *key, size_t size, NovaSlotFn init, NovaSlotFn cleanup);
void nova_thread_slot_register(void *value, NovaSlotFn cleanup);
void nova_thread_slots_close(void);
void nova_pool_slot_enter(void);
void nova_pool_slots_shutdown(void);
void nova_owner_ready(int generation, mco_coro *co);
void nova_owner_pump(void);
bool nova_owner_in_step(void);
void nova_placed_call(int target, void (*body)(void *), void *args);
void nova_os_thread_call(void (*body)(void *), void *args);
bool nova_owner_is_current(int generation);
void nova_owner_assert_current(int generation);
NovaOwnerTicket nova_owner_arm(int generation);
void nova_owner_disarm(NovaOwnerTicket ticket);
bool nova_owner_notify(NovaOwnerTicket ticket);

/* Publish before the root is runnable or from the running fiber before construction.
 * Its acquire reader also sees the initialized context. The independent
 * park word continues to carry the resumer CAS and wake token. */
static inline void nova_owner_publish_generation(NovaSpawnCtxBase *base, int generation) {
    nova_aint_store(&base->_nova_fiber_state, generation);
}

static inline int nova_owner_generation(NovaSpawnCtxBase *base) {
    return base ? nova_aint_load(&base->_nova_fiber_state) : 0;
}

/* Plan 83.4.5.7: helper — CAS fiber state. Returns true if CAS succeeded.
 * Safe для co без NovaSpawnCtxBase (legacy nova_fiber_run): base==NULL
 * → returns true (no atomic guard available, but single-shot fibers
 * doesn't have race window). */
static inline NovaSpawnCtxBase* _nova_fiber_base(mco_coro* co) {
    return co ? (NovaSpawnCtxBase*)mco_get_user_data(co) : NULL;
}

/* The word, whole. A fiber without a base (legacy nova_fiber_run) has no
 * word: IDLE, and every move below is a no-op for it -- such a fiber never
 * parks through gopark. */
static inline int32_t nova_fiber_word_load(mco_coro* co) {
    NovaSpawnCtxBase* base = _nova_fiber_base(co);
    return base ? __atomic_load_n(&base->_nova_park_state, __ATOMIC_ACQUIRE)
                : (int32_t)NOVA_FIBER_STATE_IDLE;
}

/* Whole-word CAS: the move of a transition whose legality is the word's
 * previous value (the token changes with the status). */
static inline nova_bool nova_fiber_word_cas(mco_coro* co, int32_t from, int32_t to,
                                            int success_mo, int failure_mo) {
    NovaSpawnCtxBase* base = _nova_fiber_base(co);
    if (!base) return false;
    int32_t expected = from;
    return __atomic_compare_exchange_n(&base->_nova_park_state, &expected, to,
                                       false, success_mo, failure_mo);
}

/* Take the token (if any) and report whether there was one. The fiber's
 * own commit: a token found here is a wake that arrived before the park. */
static inline nova_bool nova_fiber_token_take(mco_coro* co) {
    NovaSpawnCtxBase* base = _nova_fiber_base(co);
    if (!base) return false;
    return (__atomic_fetch_and(&base->_nova_park_state, ~(int32_t)NOVA_FW_TOKEN,
                               __ATOMIC_ACQ_REL) & NOVA_FW_TOKEN) != 0;
}

/* ── Status moves. Every one is a CAS on the word: the token rides along. ── */

/* Status CAS. A fiber without a base has no guard: true (single-shot fibers
 * have no race window). */
static inline nova_bool nova_fiber_state_cas(mco_coro* co, int32_t from, int32_t to) {
    NovaSpawnCtxBase* base = _nova_fiber_base(co);
    if (!co) return false;
    if (!base) return true;
    int32_t expected = __atomic_load_n(&base->_nova_park_state, __ATOMIC_ACQUIRE);
    for (;;) {
        if ((expected & NOVA_FW_STATUS_MASK) != from) return false;
        int32_t desired = (int32_t)((expected & ~(int32_t)NOVA_FW_STATUS_MASK) | to);
        int32_t cur = expected;
        if (__atomic_compare_exchange_n(&base->_nova_park_state, &cur, desired, false,
                                        __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
            return true;
        }
        expected = cur;
    }
}

/* Status store: a move by the fiber's own resumer after the fiber has left
 * the stage (DEAD: the body ended; IDLE: a cooperative yield). It changes
 * the status only; the token is the wakers' and is not touched. */
static inline void nova_fiber_state_store(mco_coro* co, int32_t state) {
    NovaSpawnCtxBase* base = _nova_fiber_base(co);
    if (!co || !base) return;
    int32_t expected = __atomic_load_n(&base->_nova_park_state, __ATOMIC_ACQUIRE);
    for (;;) {
        int32_t desired = (int32_t)((expected & ~(int32_t)NOVA_FW_STATUS_MASK) | state);
        if (desired == expected) return;
        int32_t cur = expected;
        if (__atomic_compare_exchange_n(&base->_nova_park_state, &cur, desired, false,
                                        __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
            return;
        }
        expected = cur;
    }
}

static inline int32_t nova_fiber_state_load(mco_coro* co) {
    return (int32_t)(nova_fiber_word_load(co) & NOVA_FW_STATUS_MASK);
}

/* The word in the park_state names (the table is at NOVA_FIBER_STATE_IDLE).
 * The readers' question is one of: genuinely waiting (WAIT, DESC), a wake
 * in flight that its own worker must dispatch (DISPATCHED), or nothing. */
static inline int32_t nova_park_state_load(mco_coro* co) {
    int32_t w = nova_fiber_word_load(co);
    int32_t status = w & NOVA_FW_STATUS_MASK;
    if (status == NOVA_PARK_DESC) return NOVA_PARK_DESC;
    if (status == NOVA_FIBER_STATE_READY_DEFERRED) return NOVA_PARK_DISPATCHED;
    if (status == NOVA_FIBER_STATE_PARKED)
        return (w & NOVA_FW_TOKEN) ? NOVA_PARK_DISPATCHED : NOVA_PARK_WAIT;
    if (status == NOVA_FIBER_STATE_RUNNING)
        return (w & NOVA_FW_TOKEN) ? NOVA_PARK_READY : NOVA_PARK_NIL;
    return NOVA_PARK_NIL;
}

/* ===== Plan 110.2.1.a (D188 R3): cancel-shield primitives =====
 *
 * The mask depth counter lives in NovaSpawnCtxBase (per-fiber state,
 * survives mco_yield/resume + worker migration). Inc/dec on enter/leave
 * of `consume X = expr { body }` scope; cancel-receive sites consult
 * load() and defer the throw while > 0.
 *
 * NULL-safe для legacy fibers без base (treated as no-shield, mask==0). */

static inline void nova_cancel_mask_inc(mco_coro* co) {
    if (!co) return;
    NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);
    if (!base) return;
    (void)nova_aint_inc(&base->_nova_cancel_mask_count);
}

static inline void nova_cancel_mask_dec(mco_coro* co) {
    if (!co) return;
    NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);
    if (!base) return;
    (void)nova_aint_fetch_sub_release(&base->_nova_cancel_mask_count);
}

static inline int32_t nova_cancel_mask_load(mco_coro* co) {
    if (!co) return 0;
    NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);
    if (!base) return 0;
    return nova_aint_load(&base->_nova_cancel_mask_count);
}

/* Convenience: query mask for currently-running fiber. */
static inline int32_t nova_cancel_mask_active(void) {
    return nova_cancel_mask_load(mco_running());
}

/* Plan 110.2.2.a: deadline accessors. _nova_cancel_deadline_ns не атомарен
 * (per-fiber single-writer: enter→leave; suspend сайт читает только когда
 * mask>0 значит этот же fiber выполняет тело consume{}).
 *
 * ПОЧЕМУ ЭТО БЕЗОПАСНО ПРИ МИГРАЦИИ (реестр №443, разбор 2026-08-16). Прежняя
 * формулировка «int64 на 64-битных atomic by alignment» — НЕ аргумент:
 * выравнивание даёт неразорванность, но не порядок между потоками. Настоящий
 * аргумент — переход файбера с воркера на воркер идёт через две двери:
 *   уход:   nova_fiber_state_store(IDLE)        — RELEASE  (sync.h)
 *   приход: nova_fiber_state_cas(IDLE→RUNNING)  — ACQ_REL  (sync.h)
 * Всё, что файбер писал до ухода, happens-before всего, что он читает после
 * прихода — для ЭТОГО поля и для остальных десяти обычных полей base
 * (_nova_saved_fail_top, _nova_worker_slot, _nova_fiber_scope, ...) одинаково.
 * Атомарность нужна только полям, которые трогает ЧУЖОЙ поток без перехода:
 * _nova_cancel_mask_count (декремент после миграции — но и он читается чужим
 * при cancel-check), _nova_fiber_state, _nova_park_state.
 * Инвариант держит страж check-fiber-migration-ordering: ослабь любую дверь —
 * покраснеет он, а не рассыплются одиннадцать полей молча. */
static inline void nova_cancel_deadline_set(mco_coro* co, int64_t ns) {
    if (!co) return;
    NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);
    if (!base) return;
    base->_nova_cancel_deadline_ns = ns;
}

static inline int64_t nova_cancel_deadline_get(mco_coro* co) {
    if (!co) return 0;
    NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);
    if (!base) return 0;
    return base->_nova_cancel_deadline_ns;
}

/* Plan 110.2.1.a (D188 R3): ConsumeScope shield entry/exit.
 *
 * Plan 173 Ф.5 п.2 (D192-РЕТРАКТ, §3a 2026-06-26): `nv_consume_enter_shield`
 * теперь НЕ армит deadline на scope — только инкрементирует cancel-mask
 * (кооперативная отмена отложена, cleanup ВСЕГДА добегает; форс-прерывания
 * cleanup'а НЕ СУЩЕСТВУЕТ). Параметр `threshold_ms` сохранён в сигнатуре
 * как источник ПОРОГА watchdog-варна (3-level D192-resolution живёт в
 * codegen consume-prologue), но деадлайн армится ТОЛЬКО вокруг самого
 * cleanup-вызова — парой `nv_cleanup_watchdog_arm/disarm` ниже. Возврат
 * prev_deadline сохранён для symmetry restore на leave (D197 re-entrance:
 * consume внутри cleanup-тела наследует корректный outer-арм). */
static inline int64_t nv_consume_enter_shield(int threshold_ms) {
    (void)threshold_ms;  /* порог применяется в nv_cleanup_watchdog_arm */
    mco_coro* co = mco_running();
    if (!co) return 0;  /* main thread / non-fiber — shield is no-op */
    int64_t prev_deadline = nova_cancel_deadline_get(co);
    nova_cancel_mask_inc(co);
    return prev_deadline;
}

static inline void nv_consume_leave_shield(int64_t prev_deadline) {
    mco_coro* co = mco_running();
    if (!co) return;
    nova_cancel_mask_dec(co);
    /* Plan 110.x fix: restore outer's deadline (or 0 если outermost). */
    nova_cancel_deadline_set(co, prev_deadline);
}

/* Plan 173 Ф.5 п.2 (D192-ретракт): watchdog-порог АРМИТСЯ только на время
 * cleanup-вызова («fiber застрял в CLEANUP» — не в body). Превышение порога
 * на suspend-точке внутри cleanup'а → stderr-ВАРН (nv_shield_check_deadline),
 * НЕ прерывание: cleanup продолжает бежать до конца. threshold_ms == 0
 * (#realtime bypass D198) → не армим. Пара arm/disarm стекуется через
 * prev-значение (D197 re-entrance-safe). */
static inline int64_t nv_cleanup_watchdog_arm(int threshold_ms) {
    mco_coro* co = mco_running();
    if (!co) return 0;
    int64_t prev = nova_cancel_deadline_get(co);
    if (threshold_ms > 0) {
        nova_cancel_deadline_set(co,
            (int64_t)uv_hrtime() + (int64_t)threshold_ms * 1000000LL);
    } else {
        nova_cancel_deadline_set(co, 0);
    }
    return prev;
}

static inline void nv_cleanup_watchdog_disarm(int64_t prev) {
    mco_coro* co = mco_running();
    if (!co) return;
    nova_cancel_deadline_set(co, prev);
}

/* Plan 173 Ф.5 п.2 (D192-РЕТРАКТ, §3a): watchdog-check на suspend-точках
 * (Time.sleep, nova_fiber_yield, future Net I/O). Если watchdog армлен
 * (nv_cleanup_watchdog_arm — только на время cleanup-вызова) и порог
 * превышен — печатается stderr-ВАРН «fiber застрял в cleanup» и деадлайн
 * ЗАНУЛЯЕТСЯ (one-shot: варн не спамится на каждой последующей
 * suspend-точке). НИКАКОГО прерывания: cleanup продолжает бежать до конца
 * («defer всегда добегает», ни один из 7 языков-планки не форс-прерывает
 * cleanup). Прежний механизм — throw CleanupTimeoutError
 * (`_nova_throw_cleanup_timeout_fn` + string-fallback) — УДАЛЁН вместе с
 * самим типом (D192-ретракт); превышение порога наблюдаемо структурно в
 * ResourceTrace exit-событии (duration_ms/overrun — D185 amend).
 *
 * Idempotent: returns immediately on no-shield / no-deadline / not
 * exceeded. Safe to call at every suspend site без performance cost
 * на the hot non-shielded path. */
static inline void nv_shield_check_deadline(void) {
    mco_coro* co = mco_running();
    if (!co) return;
    if (nova_cancel_mask_load(co) == 0) return;  /* no shield active */
    int64_t deadline = nova_cancel_deadline_get(co);
    if (deadline == 0) return;  /* not armed / #realtime bypass (D198) */
    int64_t now = (int64_t)uv_hrtime();
    if (now <= deadline) return;  /* within budget */
    int over_ms = (int)((now - deadline) / 1000000LL);
    if (over_ms < 0) over_ms = 0;
    /* One-shot: disarm so the warn fires once per cleanup overrun. The
     * cancel-mask stays intact (cancel remains deferred until cleanup
     * completes); nv_cleanup_watchdog_disarm restores the outer state. */
    nova_cancel_deadline_set(co, 0);
    fflush(stdout);
    fprintf(stderr,
        "nova: warning: fiber stuck in cleanup: %d ms over watchdog threshold "
        "(cleanup keeps running; D192 retracted — no force-interrupt)\n",
        over_ms);
}

/* Forward-decl для использования из spawn_into. */
static inline void nova_sched_grow_state(NovaFiberQueue* scope, int new_cap);

/* Create a fiber and push it into the scope queue without resuming it.
 * Plan 22 Ф.7: grow arrays через nova_scope_grow если count >= capacity.
 * Hard cap НЕТ — управляется только managed-heap размером. */
static inline void nova_fiber_spawn_into(NovaFiberQueue* q,
                                         void (*entry)(mco_coro*),
                                         void* user) {
    if (q->count >= q->capacity) {
        nova_scope_grow(q, q->count + 1);
        /* Если sched_state allocated — он тоже grow'нется через
         * nova_sched_grow_state (capacity sync). */
        nova_sched_grow_state(q, q->capacity);
    }
    mco_desc desc = _NOVA_MCO_DESC_INIT(entry);
    desc.user_data = user;
    mco_coro* co = NULL;
    mco_result r = mco_create(&co, &desc);
    if (r != MCO_SUCCESS || co == NULL) {
        fprintf(stderr, "nova: fiber create failed (%d)\n", (int)r);
        abort();
    }
    nova_fiber_post_create(co);  /* Plan 82 Ф.1: patch ctx.stack_limit (Windows) */
    _nova_gc_add_fiber_roots(co);
    q->fibers[q->count]    = co;
    q->fiber_ctx[q->count] = user;            /* GC root: SpawnCtx reachable via managed array */
    q->fiber_fail_top[q->count] = NULL;       /* fresh fiber: empty fail-stack */
    q->fiber_interrupt_top[q->count] = NULL;  /* and empty interrupt-stack */
    q->fiber_handler_iframe[q->count] = NULL; /* handler-arm context: none yet */
    q->fiber_finalizer_stack[q->count] = NULL;/* Application finalizers: none */
    /* Plan 201 trace-per-fiber: fresh per-fiber error-diag bucket (single-
     * thread/bootstrap path). Parent thread allocates it here; the fiber's
     * OWN first resume (nova_supervised_step, below) points the active TLS
     * pointer at it before mco_resume — this function itself never runs
     * the fiber, so pointing the TLS pointer here would be pointless (and
     * wrong: this runs on the SPAWNING thread/fiber, not the new one). */
    q->fiber_error_state[q->count] =
        (NovaFiberErrorState*)nova_alloc(sizeof(NovaFiberErrorState));
    q->fiber_error[q->count] = NULL;
    q->fiber_did_throw[q->count] = NULL;
    /* Inherit current handler-state: новый fiber видит handlers из enclosing
     * scope. Heap-allocate snapshot. */
    q->fiber_effect_snapshot[q->count] =
        (NovaEffectSnapshot*)nova_alloc(sizeof(NovaEffectSnapshot));
    nova_effect_snapshot_save(q->fiber_effect_snapshot[q->count]);
    /* Release-store pairs with the cross-thread acquire-loads of
     * scope->count on the wake/cancel paths (nova_sched.h entry gates). */
    __atomic_store_n(&q->count, q->count + 1, __ATOMIC_RELEASE);
}

/* Active scope queue + current fiber slot index — used by spawn-entry to
 * report errors back to the scope, and by main-flow Time.sleep dispatch.
 * Set by:
 *  - nova_supervised_step around each mco_resume (fiber-active context)
 *  - emit_supervised entry/exit (main-flow scope context)
 * Externally linked so codegen can write to it from emitted C. */
/* Plan 44.5 Layer 5 deferred-unlock: set by park_with_unlock before mco_yield;
 * called by scheduler (worker loop / supervised_step) after mco_resume returns.
 *
 * Registry 221.1 №1988 (class): the pair belongs to the OS THREAD exactly as
 * the handler slots do (nova_rt.h, "Effect-handler TLS slots"), so its address
 * is re-read on the current thread at every access. It was left out of that
 * class: a fiber parked with a pending unlock on one thread, was resumed on
 * another, and the post-resume drain — through an address the optimizer kept
 * in a callee-saved register across the switch — zeroed the PREVIOUS thread's
 * slot. That thread was between another park's stash and its own drain, so the
 * mutex was never released: the residual MPMC freeze (221.1, 2026-12-08). */
#ifdef _MSC_VER
__declspec(thread) extern void (*_nova_park_unlock_fn_tls)(void*);
__declspec(thread) extern void*           _nova_park_unlock_arg_tls;
#else
extern __thread void (*_nova_park_unlock_fn_tls)(void*);
extern __thread void*           _nova_park_unlock_arg_tls;
#endif
static inline NOVA_NOINLINE void (**nova_park_unlock_fn_slot(void))(void*) {
    NOVA_SLOT_BARRIER();
    return &_nova_park_unlock_fn_tls;
}
#define _nova_park_unlock_fn  (*nova_park_unlock_fn_slot())
static inline NOVA_NOINLINE void** nova_park_unlock_arg_slot(void) {
    NOVA_SLOT_BARRIER();
    return &_nova_park_unlock_arg_tls;
}
#define _nova_park_unlock_arg (*nova_park_unlock_arg_slot())
#ifdef _MSC_VER
/* Plan 44.7: preemption pointer. Each worker thread sets this (in
 * _worker_main) to point at its own NovaWorker.preempt_flag. The sysmon
 * thread raises that flag on a timeslice overrun; codegen safepoints
 * (nova_preempt_check) dereference this ptr to read the LIVE flag and
 * cooperatively yield. NULL on the main thread / single-thread mode → the
 * safepoint is a pure no-op. A snapshot wouldn't work — the worker thread
 * is stuck inside mco_resume for the whole CPU-loop and can't re-copy. */
__declspec(thread) extern volatile int*   _nova_preempt_ptr;
#else
/* Plan 44.7: preemption pointer. Each worker thread sets this (in
 * _worker_main) to point at its own NovaWorker.preempt_flag. The sysmon
 * thread raises that flag on a timeslice overrun; codegen safepoints
 * (nova_preempt_check) dereference this ptr to read the LIVE flag and
 * cooperatively yield. NULL on the main thread / single-thread mode → the
 * safepoint is a pure no-op. A snapshot wouldn't work — the worker thread
 * is stuck inside mco_resume for the whole CPU-loop and can't re-copy. */
extern __thread volatile int*   _nova_preempt_ptr;
#endif

/* Plan 44.7: branch-hint macro — codegen emits NOVA_UNLIKELY(_nova_should_yield)
 * at every safepoint, so the not-taken path must stay cheap. */
#if defined(__GNUC__) || defined(__clang__)
#  define NOVA_UNLIKELY(x) __builtin_expect(!!(x), 0)
#else
#  define NOVA_UNLIKELY(x) (x)
#endif

/* ─── presume-cas-gate window (221.1 №446/№447, revision plan 250, 2026-08-08):
 * THE single `mco_resume` call-site in the whole runtime ──────────────────
 *
 * BEFORE this function existed, four sites each open-coded "restore TLS →
 * CAS-gate → mco_resume → classify" independently (_worker_main main loop,
 * _worker_main cleanup-drain, _worker_run_one_fiber, nova_supervised_step).
 * Two of the four copies had the SAME latent bug (№446): `_nova_state_owned`
 * defaulted to `true` OUTSIDE the `mco_status(co) == MCO_SUSPENDED` branch,
 * so a duplicate pop of an already-DEAD `co` (source: the wake_pending
 * duplicate-push race the code itself documents, runtime.c) skipped the CAS
 * entirely yet still reached the dead-fiber destroy/sweep path — a SECOND
 * `mco_destroy` + a SECOND `nova_scope_sweep_dead_child` on the same `co`,
 * which (a) drives `pending_sweeps` negative (the `> 0` spins in this file
 * and in runtime.c can't observe a negative counter, so
 * `supervised_run_impl` returns without having actually waited for the
 * sweep) and (b) reads `co` after it has ALREADY been freed by the first
 * destroy. The cleanup-drain site had the identical shape (found by this
 * window while instrumenting — see `docs/plans/221.1-bug-sweep.md` №446
 * marker text; that entry names only two of the three ctx-based sites
 * explicitly, but the drain loop, `runtime.c` `_worker_main` cleanup tail,
 * duplicates the exact same "destroy gated on mco_status only" shape and is
 * closed by this same unification). Separately (№447), the drain site
 * resumed WITHOUT restoring `_nova_fail_top`/`_nova_interrupt_top`/
 * `_nova_active_scope`/`_nova_active_slot`/effect-snapshot at all (§10 of
 * `docs/dev/mn-coding-conventions.md`), and unconditionally overwrote
 * PARKED with IDLE post-resume.
 *
 * Structural fix (mn-coding-conventions.md §0.5 — consolidation, not another
 * guard): ONE function owns "outer TLS save → CAS gate → resume → outer TLS
 * restore → classify → deferred park-unlock". Every call site gets an
 * `owned=false` outcome whenever co was not SUSPENDED at entry OR the CAS
 * was lost — in BOTH cases the caller MUST NOT touch `co` again (no
 * destroy, no sweep, no state-store): the structural invariant this closes
 * is "no action over `co` outside a WON CAS", enforced by construction
 * (single call site, guarded by `scripts/guards/check-single-mco-resume.sh`)
 * rather than by convention repeated at N call sites.
 *
 * `tls_ctx` + the `restore_inner`/`save_inner` hooks let each of the four
 * call sites install/save ITS OWN notion of "the fiber's saved TLS" (a
 * `NovaSpawnCtxBase*` for the three ctx-based sites vs a `(queue, slot)`
 * pair for `nova_supervised_step`'s array-based bookkeeping) while sharing
 * the "outer" (caller's) TLS save/restore, the CAS gate, the ONE
 * `mco_resume`, the dead/parked classification, and the deferred park-
 * unlock — all of which ARE identical across every site (they were already
 * textually near-identical copies before this window; that duplication is
 * exactly the "convention on N sites, not structure" pattern §11 of the
 * same convention doc warns about). */
typedef struct NovaResumeOutcome {
    /* CAS won this call: `co` was resumed under this call, and the caller
     * is now the SOLE owner — it MUST classify/dispose `co` (dead → destroy
     * + sweep; parked → leave to the waker; yielded → requeue).
     * false: `co` was NOT MCO_SUSPENDED at entry (already DEAD — duplicate
     * pop, or transiently RUNNING/NORMAL on another thread) OR the CAS was
     * lost to a concurrent resumer. Either way `co` was NOT resumed by this
     * call and the caller MUST NOT touch it further — no destroy, no sweep,
     * no state-store, no further mco_status read (it may already be freed
     * by whoever legitimately owns it). */
    bool owned;
    /* Valid iff owned: mco_status(co) == MCO_DEAD immediately after resume. */
    bool dead;
    /* Valid iff owned && !dead: park_state is WAIT/DISPATCHED — the fiber
     * genuinely parked (timer/channel wait), as opposed to a cooperative
     * yield (preemption / runtime.yield). */
    bool parked;
} NovaResumeOutcome;

/* Caller-supplied hooks: install (`restore_inner`) the fiber's own saved
 * TLS into the global TLS slots before resume, and save (`save_inner`) the
 * fiber's TLS back into its own storage after resume — BEFORE this function
 * restores the caller's ("outer") TLS. NULL is a valid no-op (legacy
 * one-shot fibers with no ctx, and — defensively — array-based callers that
 * choose to inline their own restore instead). */
typedef void (*NovaFiberTlsHook)(void* ctx);

/* Defined in nova_sched.h (included after this header); forward declaration
 * so nova_resume_fiber's deschedule handshake can complete a wake win that
 * landed before the fiber was fully descheduled. */
static inline void _nova_goready_dispatch(mco_coro* co, NovaSpawnCtxBase* base);

static inline NovaResumeOutcome nova_resume_fiber(mco_coro* co, void* tls_ctx,
                                                    NovaFiberTlsHook restore_inner,
                                                    NovaFiberTlsHook save_inner) {
    NovaResumeOutcome out;
    out.owned  = false;
    out.dead   = false;
    out.parked = false;

    if (mco_status(co) != MCO_SUSPENDED) {
        /* №446: default is NOT owned. A duplicate pop of an already-DEAD
         * (or otherwise non-SUSPENDED) co must never fall through to
         * destroy/sweep in the caller — gated on `out.owned` there. */
        return out;
    }
    out.owned = (bool)nova_fiber_state_cas(co, NOVA_FIBER_STATE_IDLE,
                                                NOVA_FIBER_STATE_RUNNING);
    if (!out.owned) {
        /* Lost the CAS: another thread holds RUNNING right now. Do not
         * touch co in any way — no resume, no TLS restore, no further
         * mco_status read past this point (the winner may finish and
         * destroy it at any moment). */
        return out;
    }

    /* №656: the first start of a fiber dispatched by nova_runtime_spawn_into,
     * counted once. The spawner sets co->nova_first_run_pending before the
     * fiber is published; only the winner of the CAS above gets here, and it
     * clears the mark, so no later resume counts again. The mark lives on
     * the coroutine, not in the spawn context: _nova_worker_slot returns
     * below zero for fibers without a parent scope, for a displaced fiber
     * (-2) and at the epilogue, none of which is a first start. Counted =
     * passed this gate; the body running is not what the counter proves. */
    if (co->nova_first_run_pending) {
        co->nova_first_run_pending = 0;
        nova_diag656_count_first_run();
    }

    int owner = nova_owner_generation((NovaSpawnCtxBase*)mco_get_user_data(co));
    if (owner) nova_owner_assert_current(owner);
    /* Save the caller's ("outer") TLS, install the fiber's own. */
    NovaFiberQueue*      outer_scope     = _nova_active_scope;
    int                  outer_slot      = _nova_active_slot;
    NovaFailFrame*       outer_fail      = _nova_fail_top;
    NovaInterruptFrame*  outer_interrupt = _nova_interrupt_top;
    NovaInterruptFrame*  outer_iframe    = _nova_current_handler_iframe;
    NovaFinalizerStack*  outer_finalizers = _nova_active_finalizer_stack;
    NovaFiberErrorState* outer_error     = nova_error_state_active();
    NovaEffectSnapshot   outer_effects;
    nova_effect_snapshot_save(&outer_effects);

    if (restore_inner) restore_inner(tls_ctx);

    /* ← THE single mco_resume call-site in the runtime. Return checked
     * (only `nova_supervised_step` used to check this pre-unification) —
     * a non-SUCCESS result means minicoro itself rejected the resume
     * (API misuse / corrupted coro), an unrecoverable runtime invariant
     * violation, not a Nova-level error — `abort()` is the correct
     * reaction per mn-coding-conventions.md §0.6 ("нарушен инвариант
     * рантайма — abort() с дампом"). */
    mco_result _nova_resume_r = mco_resume(co);
    if (_nova_resume_r != MCO_SUCCESS) {
        fprintf(stderr, "nova: fiber resume failed (%d)\n", (int)_nova_resume_r);
        abort();
    }

    /* A fiber that just ran to completion (MCO_DEAD) freed its worker slot
     * in its own epilogue (nova_scope_free_slot) BEFORE this point — the
     * slot may already be reused by a concurrent alloc_slot on another
     * worker, so saving its TLS back into the scope's per-slot arrays would
     * race the new occupant (and is useless: the fiber never resumes).
     * Skip the save for the dead; the outer-TLS restore below still runs. */
    if (save_inner && mco_status(co) != MCO_DEAD) save_inner(tls_ctx);

    /* Restore the caller's TLS. */
    _nova_active_scope  = outer_scope;
    _nova_active_slot   = outer_slot;
    _nova_fail_top      = outer_fail;
    _nova_interrupt_top = outer_interrupt;
    _nova_current_handler_iframe = outer_iframe;
    _nova_active_finalizer_stack = outer_finalizers;
    _nova_error_state_p = outer_error;
    nova_effect_snapshot_restore(&outer_effects);

    if (mco_status(co) == MCO_DEAD) {
        out.dead = true;
    } else {
        /* Vela В1: read once, decide on the word. PARKED is the wait itself;
         * a token on it is a wake its winner left for this worker (below). */
        out.parked = (nova_fiber_state_load(co) == NOVA_FIBER_STATE_PARKED);
    }

    /* Deferred park-unlock: same ordering every pre-unification call site
     * used — after classification, before returning to the caller. */
    if (_nova_park_unlock_fn) {
        void (*fn)(void*) = _nova_park_unlock_fn;
        void* arg = _nova_park_unlock_arg;
        _nova_park_unlock_fn  = NULL;
        _nova_park_unlock_arg = NULL;
        fn(arg);
    }

    if (out.parked) {
        /* Deschedule handshake (Vela В1; the 221.1 park/wake TLS-class
         * note, kept). The fiber's TLS save (save_inner above) must be
         * published to whichever thread dispatches it next. One CAS on the
         * status word decides between two outcomes:
         *  - PARKED -> DESC succeeds: no waker has claimed this wait yet. DESC
         *    (RELEASE) publishes the TLS save; a later waker's DESC -> IDLE
         *    CAS (ACQUIRE) pairs with it and dispatches directly.
         *  - the word carries the token: a waker came while we were still
         *    descheduling and deliberately did not dispatch (the fiber's mco
         *    state was not SUSPENDED yet, its TLS was still being written).
         *    This worker consumes the token and dispatches here, in program
         *    order after the TLS save. The token cannot be anything else: a
         *    waker only ever adds it, and only this worker's dispatch lets
         *    the fiber run on to a park that would clear it.
         * Placed AFTER the deferred park-unlock so a woken lock-waiter never
         * spins on a mutex this thread still owes a release for. */
        int32_t w = nova_fiber_word_load(co);
        for (;;) {
            if ((w & NOVA_FW_STATUS_MASK) != NOVA_FIBER_STATE_PARKED) break;
            if (!(w & NOVA_FW_TOKEN)) {
                if (nova_fiber_word_cas(co, w, NOVA_PARK_DESC,
                                        __ATOMIC_RELEASE, __ATOMIC_ACQUIRE)) {
                    break;
                }
            } else if (nova_fiber_word_cas(co, w, NOVA_FIBER_STATE_IDLE,
                                           __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
                NovaSpawnCtxBase* pbase = _nova_fiber_base(co);
                if (pbase) _nova_goready_dispatch(co, pbase);
                break;
            }
            w = nova_fiber_word_load(co);
        }
    }

    return out;
}

/* Called from spawn-entry's catch block when the body threw.
 * Records the error message into the scope queue's slot.
 * Also signals cancellation to remaining live fibers (cooperative).
 *
 * Plan 44.5 Layer 5 note: для remote fiber'ов (running на worker под M:N
 * distribution) error propagation идёт через explicit inline code в
 * generated entry function (см. codegen emit_spawn) — не через эту
 * функцию. Worker'е _nova_active_scope = &w->scope (worker's own scope,
 * не parent) — вызов report_error пошёл бы в wrong scope. Codegen
 * routes на _c->_nova_parent_scope.first_error_atomic CAS вместо. */
/* Plan 173 Ф.3 п.1: primary-selection precedence rank среди retained ошибок
 * разных kind. Строгий порядок **PANIC > USER/USER_TYPED > CANCEL**:
 *   - PANIC (3)          — fiber-катастрофа; D13-инвариант: НЕ деградирует до
 *                          ловимого USER — panic ВСЕГДА становится primary,
 *                          даже если реальная throw-ошибка случилась раньше.
 *   - USER / USER_TYPED (2) — управляемая ошибка (реальная), приоритетнее
 *                          отмены (Go errgroup теряет её после cancel — мы нет).
 *   - CANCEL (1)         — кооперативная отмена siblings; самый низкий приоритет
 *                          (это следствие чужого падения, не корневая причина).
 * Правило overwrite: incoming становится primary ⇔ rank(incoming) > rank(current)
 * (строго больше → ties keep-first: first-PANIC-wins, first-USER-wins,
 * first-CANCEL-wins). Не-primary ошибки уходят в suppressed-карман (Ф.4). */
static inline int nova_throw_kind_precedence(NovaThrowKind kind) {
    switch (kind) {
        case NOVA_THROW_PANIC:      return 3;
        case NOVA_THROW_USER:       return 2;
        case NOVA_THROW_USER_TYPED: return 2;
        case NOVA_THROW_CANCEL:     return 1;
        default:                    return 0;
    }
}

/* Plan 49 Ф.2 → Plan 173 Ф.3 п.1: kinded report — precedence-таблица (rank выше):
 *   current=(none)  → write (любой kind)
 *   incoming rank > current rank → overwrite (PANIC бьёт USER/CANCEL; USER бьёт CANCEL)
 *   incoming rank ≤ current rank → keep (first-wins в пределах ранга)
 * Это даёт: (1) реальная ошибка surface'ится наружу даже если отмена случилась
 * раньше (Go errgroup первый-wins ТЕРЯЕТ её — у нас нет); (2) **panic ребёнка
 * ВСЕГДА становится primary** (D13 — не глотается уже-записанным USER'ом). */
/* Keep a terminated backing buffer for the legacy C-string observers.
 * Nova consumers use the recorded length, including any interior NULs. */
static inline const char* nova_fiber_error_copy(nova_str message) {
    char* bytes = (char*)nova_alloc((size_t)message.len + 1);
    if (message.len != 0) memcpy(bytes, message.ptr, (size_t)message.len);
    bytes[message.len] = 0;
    return bytes;
}

static inline nova_str nova_fiber_error_message(const char* bytes, NovaFiberErrorMeta meta) {
    if (!bytes) return nova_str_of(NULL, 0);
    return meta.size ? nova_str_of(bytes, (int64_t)(meta.size - 1)) : nova_str_from_cstr(bytes);
}

static inline uintptr_t nova_fiber_error_identity(const char* bytes, NovaFiberErrorMeta meta) {
    return meta.size ? meta.identity : (uintptr_t)bytes;
}

static inline nova_str nova_child_error_message(const NovaChildError* error) {
    return nova_fiber_error_message(error->msg, error->message);
}

static inline void nova_fiber_report_error_payload_bytes(const char* msg, NovaFiberErrorMeta message,
                                                       NovaThrowKind kind,
                                                       void* reason_ptr,
                                                       void* payload, NovaTypeId tid,
                                                       NovaErrorChain* suppressed) {
    if (!_nova_active_scope || _nova_active_slot < 0) return;
    _nova_active_scope->fiber_error[_nova_active_slot] = msg;
    NovaFiberQueue* q = _nova_active_scope;
    if (q->first_error == NULL) {
        q->first_error = msg;
        q->first_error_message = message;
        q->first_error_kind = kind;
        q->first_error_reason = reason_ptr;
        q->first_error_payload = payload;
        q->first_error_tid = tid;
        q->first_error_site  = _nova_throw_site;   /* №445/D462 */
        q->first_error_trace = _nova_throw_trace;  /* №445/D462 */
        q->first_error_suppressed = suppressed;   /* 173.4 Ф.2(а) */
    } else if (nova_throw_kind_precedence(kind) >
               nova_throw_kind_precedence(q->first_error_kind)) {
        /* incoming rank выше — overwrite primary. PANIC бьёт USER/CANCEL
         * (D13: panic не деградирует до ловимого USER); USER бьёт CANCEL
         * (реальная ошибка приоритетнее отмены). Ties → keep-first. */
        q->first_error = msg;
        q->first_error_message = message;
        q->first_error_kind = kind;
        q->first_error_reason = reason_ptr;
        q->first_error_payload = payload;
        q->first_error_tid = tid;
        q->first_error_site  = _nova_throw_site;   /* №445/D462 */
        q->first_error_trace = _nova_throw_trace;  /* №445/D462 */
        q->first_error_suppressed = suppressed;   /* 173.4 Ф.2(а) */
    }
    /* USER errors також сигналят cancel_requested (peer fibers пробудятся
     * и выйдут через CANCEL); CANCEL errors не сбрасывают чужие USER'ы. */
    nova_abool_store(&q->cancel_requested, true);
}

static inline void nova_fiber_report_error_payload_diag(const char* msg,
                                                       NovaThrowKind kind, void* reason_ptr,
                                                       void* payload, NovaTypeId tid,
                                                       NovaErrorChain* suppressed) {
    nova_fiber_report_error_payload_bytes(msg, nova_fiber_c_error_meta(), kind, reason_ptr, payload, tid, suppressed);
}

static inline void nova_fiber_report_error_payload_str(nova_str msg,
                                                      NovaThrowKind kind, void* reason_ptr,
                                                      void* payload, NovaTypeId tid,
                                                      NovaErrorChain* suppressed) {
    if (!_nova_active_scope || _nova_active_slot < 0) return;
    nova_fiber_report_error_payload_bytes(nova_fiber_error_copy(msg), nova_fiber_error_meta(msg),
                                         kind, reason_ptr, payload, tid, suppressed);
}

static inline void nova_fiber_report_error_diag(const char* msg,
                                                NovaThrowKind kind,
                                                void* reason_ptr,
                                                NovaErrorChain* suppressed) {
    nova_fiber_report_error_payload_diag(msg, kind, reason_ptr, NULL, NOVA_TID_NONE, suppressed);
}

/* Backward-compatible wrapper для existing codegen — старый report_error
 * без kind/reason считает throw USER (текущая семантика). Когда codegen
 * перейдёт на kinded-emit, эту обёртку можно будет удалить. */
/* 173.4 Ф.2(а): СТАРАЯ ФОРМА СОХРАНЕНА ТРЁХАРГУМЕНТНОЙ. На неё ссылается
 * ВКОМПИЛИРОВАННЫЙ шаблон оболочки novac (`shell.tpl.c`, перегенерируется
 * отдельной волной в чужом репозитории). Добавление параметра К СУЩЕСТВУЮЩЕЙ
 * функции — слом ABI для всего, что вшито снимком, и лечится он НЕ «просто
 * запушить»: снимок живёт в другом дереве и обновляется своей волной.
 * Расширенная форма живёт под НОВЫМ именем `_diag` — тот же приём, что у
 * `nova_rethrow_scope_diag`. */
static inline void nova_fiber_report_error_kinded(const char* msg,
                                                  NovaThrowKind kind,
                                                  void* reason_ptr) {
    nova_fiber_report_error_diag(msg, kind, reason_ptr, NULL);
}

static inline void nova_fiber_report_error(const char* msg) {
    nova_fiber_report_error_kinded(msg, NOVA_THROW_USER, NULL);
}

/* Plan 49 Ф.5: M:N cross-worker kinded error report.
 * Worker fiber'е (parent_scope != NULL): CAS msg pointer + USER-precedence
 * для kind. Используется emit_spawn в remote-error-path (vs local
 * report_error_kinded). Reader main supervised_run видит kind/reason
 * через usual release/acquire на msg pointer.
 *
 * Algorithm (see the body for the publication order):
 *   lock child_lock;
 *   exp = load(first_error_atomic);
 *   if exp == NULL, or rank(incoming) > rank(current): fields, then CAS -> msg;
 *   else keep. unlock.
 * The CAS publishes; it does not elect between concurrent writers -- the
 * lock does, so a report's fields are never another report's. */
/* Plan 83.10 (2026-05-25): extended signature — payload + tid для
 * typed throw routing. NULL payload + 0 tid OK для legacy USER/CANCEL
 * (string throws). Worker catch passes _ff.error_user_payload +
 * _ff.error_user_type_id. */
static inline void nova_fiber_report_atomic_bytes(NovaFiberQueue* parent,
                                                  const char* msg, NovaFiberErrorMeta message,
                                                   NovaThrowKind kind,
                                                   void* reason_ptr,
                                                   void* payload,
                                                   NovaTypeId tid) {
    if (!parent || !msg) return;
    /* Publication order (registry 221.1, the child error report published
     * in two steps): the four fields first, the pointer last. The pointer
     * is what a reader acquires; a release CAS on it carries the fields
     * written before it. The fields used to be written AFTER the CAS won --
     * a competing writer (or the scope's drive thread) that read the kind
     * next to the fresh pointer could read the previous report's kind.
     *
     * The fields cannot be written ahead of the CAS by two writers at
     * once: the loser of the CAS would have overwritten the winner's
     * fields with its own. So the writers are serialized on the queue's
     * child_lock -- the same lock the per-slot retention below uses. Under
     * it the CAS cannot fail (no other writer, the pointer is never
     * cleared), and the lock is never held across a wait. */
    int _fl_exp = 0;
    while (!__atomic_compare_exchange_n(
                &parent->child_lock, &_fl_exp, 1,
                false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        _fl_exp = 0;
    }
    const void* expected = nova_aptr_load(&parent->first_error_atomic);
    if (expected != NULL) {
        /* Already reported: precedence check (Plan 173 Ф.3 п.1).
         * Overwrite <=> rank(incoming) > rank(current) -- strict order
         * PANIC > USER/USER_TYPED > CANCEL. A child's PANIC beats a
         * recorded USER (D13 -- it does not degrade to a catchable one);
         * USER beats CANCEL. */
        NovaThrowKind cur_kind = (NovaThrowKind)__atomic_load_n(
            &parent->first_error_atomic_kind, __ATOMIC_ACQUIRE);
        if (nova_throw_kind_precedence(kind) <=
            nova_throw_kind_precedence(cur_kind)) {
            /* Keep existing (equal-or-lower rank -> first-wins within a rank). */
            __atomic_store_n(&parent->child_lock, 0, __ATOMIC_RELEASE);
            return;
        }
    }
    __atomic_store_n(&parent->first_error_atomic_kind, kind, __ATOMIC_RELEASE);
    __atomic_store_n(&parent->first_error_atomic_reason, reason_ptr, __ATOMIC_RELEASE);
    __atomic_store_n(&parent->first_error_atomic_payload, payload, __ATOMIC_RELEASE);
    __atomic_store_n(&parent->first_error_atomic_tid, (unsigned int)tid, __ATOMIC_RELEASE);
    parent->first_error_atomic_message = message;
    const void* exp_for_cas = expected;
    (void)nova_aptr_cas(&parent->first_error_atomic, &exp_for_cas, (const void*)msg);
    if (expected == NULL) nova_abool_store(&parent->cancel_requested, true);
    __atomic_store_n(&parent->child_lock, 0, __ATOMIC_RELEASE);
}

static inline void nova_fiber_report_atomic_kinded(NovaFiberQueue* parent,
                                                   const char* msg, NovaThrowKind kind,
                                                   void* reason_ptr, void* payload, NovaTypeId tid) {
    nova_fiber_report_atomic_bytes(parent, msg, nova_fiber_c_error_meta(), kind, reason_ptr, payload, tid);
}

static inline void nova_fiber_report_atomic_str(NovaFiberQueue* parent,
                                                nova_str msg, NovaThrowKind kind,
                                                void* reason_ptr, void* payload, NovaTypeId tid) {
    if (!parent) return;
    nova_fiber_report_atomic_bytes(parent, nova_fiber_error_copy(msg), nova_fiber_error_meta(msg),
                                  kind, reason_ptr, payload, tid);
}

/* Read the pointer and metadata under the same lock as publication. */
static inline const char* nova_scope_first_error_snapshot_message(NovaFiberQueue* q,
                                                                NovaThrowKind* kind,
                                                                void** payload,
                                                                NovaTypeId* tid,
                                                                NovaFiberErrorMeta* message) {
    if (!q || !nova_aptr_load(&q->first_error_atomic)) return NULL;
    int expected = 0;
    while (!__atomic_compare_exchange_n(&q->child_lock, &expected, 1, false,
                                        __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        expected = 0;
    }
    const char* msg = (const char*)nova_aptr_load(&q->first_error_atomic);
    if (msg) {
        *kind = (NovaThrowKind)__atomic_load_n(&q->first_error_atomic_kind, __ATOMIC_ACQUIRE);
        *payload = __atomic_load_n(&q->first_error_atomic_payload, __ATOMIC_ACQUIRE);
        *tid = (NovaTypeId)__atomic_load_n(&q->first_error_atomic_tid, __ATOMIC_ACQUIRE);
        *message = q->first_error_atomic_message;
    }
    __atomic_store_n(&q->child_lock, 0, __ATOMIC_RELEASE);
    return msg;
}

static inline const char* nova_scope_first_error_snapshot(NovaFiberQueue* q,
                                                          NovaThrowKind* kind,
                                                          void** payload,
                                                          NovaTypeId* tid) {
    NovaFiberErrorMeta message;
    return nova_scope_first_error_snapshot_message(q, kind, payload, tid, &message);
}

/* Plan 173.0 Ф.2 (A2.3): per-child kinded error report for the M:N remote
 * path. Wraps nova_fiber_report_atomic_kinded (UNCHANGED — still the cheap
 * single-slot cancel-signal / first-error fast path the existing re-throw
 * tail reads) with a per-slot write into this child's OWN
 * parent->child_error[base->_nova_parent_slot] entry — no CAS, no
 * collapsing: each child owns a disjoint index (assigned once at spawn
 * time by nova_scope_alloc_child_slot, never shared), so concurrent
 * siblings writing their own slots never race each other.
 *
 * Ordering (R2 happens-before, §EXEC risk R2): called from the spawn
 * entry-function's catch block STRICTLY BEFORE the epilogue's
 * `nova_aint_fetch_sub_release(&pending_remote)` a few lines later in the
 * SAME thread's program order (emit_c.rs emit_spawn) — the identical
 * ordering discipline this file already documents for first_error_atomic
 * ("read через nova_aptr_load(acquire) в main thread после
 * pending_remote == 0 — корректный happens-before", NovaFiberQueue comment
 * above); child_error[] rides the same established guarantee. */
static inline void nova_fiber_report_child_bytes(NovaSpawnCtxBase* base,
                                                const char* msg, NovaFiberErrorMeta message,
                                                NovaThrowKind kind,
                                                void* reason_ptr,
                                                void* payload,
                                                NovaTypeId tid,
                                                NovaErrorChain* suppressed) {
    if (!base || !base->_nova_parent_scope || !msg) return;
    NovaFiberQueue* parent = base->_nova_parent_scope;
    int slot = base->_nova_parent_slot;
    /* Plan 173.2 (supervision-as-effect): deferred-decision mode. When the
     * scope entered with an ambient Supervisor handler (has_supervisor
     * stamped by codegen at scope entry, before any spawn), a child failure
     * must NOT unilaterally elect itself primary nor broadcast cancellation
     * — that is the Supervisor's decision, taken serially on the scope's
     * drive thread (nova_supervised_process_decisions). Report goes ONLY to
     * this child's own retention slot; `published` release-store pairs with
     * the drive thread's acquire-load (per-slot happens-before for the
     * DURING-drain read).
     *
     * Fallback to the default path below when no slot is available (slot<0
     * can only mean the bootstrap/local path, which never calls this fn) —
     * an error must never be dropped silently. */
    /* [p-vela2 fix, №173/№243, 2026-08-02]: `child_lock` — pairs with
     * nova_scope_grow_children's copy+swap (see NovaFiberQueue.child_lock
     * field doc for the full race this closes: this thread's read of
     * `parent->child_error`/`child_capacity` must not straddle a
     * concurrent grow's pointer swap, or the write below lands in the
     * about-to-be-orphaned old array and is never seen again). Held only
     * across THIS function's read-then-write of one slot — cheap relative
     * to a child fiber's own throw/unwind cost, and grows are rare
     * (O(log2 n) per scope) so contention with nova_scope_grow_children is
     * brief and infrequent; siblings writing DIFFERENT slots still fully
     * serialize against each other here (they didn't before), which is a
     * new but small cost, not a correctness concession. */
    int _cl_exp = 0;
    while (!__atomic_compare_exchange_n(
                &parent->child_lock, &_cl_exp, 1,
                false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        _cl_exp = 0;
    }
    if (parent->has_supervisor
        && slot >= 0 && parent->child_error && slot < parent->child_capacity) {
        parent->child_error[slot].msg     = msg;
        parent->child_error[slot].message = message;
        parent->child_error[slot].kind    = kind;
        parent->child_error[slot].reason  = reason_ptr;
        parent->child_error[slot].payload = payload;
        parent->child_error[slot].tid     = tid;
        parent->child_error[slot].suppressed = suppressed;  /* 173.4 Ф.2(в) */
        nova_abool_store(&parent->child_error[slot].published, true);
        __atomic_store_n(&parent->child_lock, 0, __ATOMIC_RELEASE);
        return;
    }
    /* The atomic report takes and releases child_lock itself (its
     * publication order needs the writers serialized). */
    __atomic_store_n(&parent->child_lock, 0, __ATOMIC_RELEASE);
    nova_fiber_report_atomic_bytes(parent, msg, message, kind, reason_ptr, payload, tid);
    _cl_exp = 0;
    while (!__atomic_compare_exchange_n(
                &parent->child_lock, &_cl_exp, 1,
                false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        _cl_exp = 0;
    }
    if (slot >= 0 && parent->child_error && slot < parent->child_capacity) {
        parent->child_error[slot].msg     = msg;
        parent->child_error[slot].message = message;
        parent->child_error[slot].kind    = kind;
        parent->child_error[slot].reason  = reason_ptr;
        parent->child_error[slot].payload = payload;
        parent->child_error[slot].tid     = tid;
        parent->child_error[slot].suppressed = suppressed;  /* 173.4 Ф.2(в) */
        nova_abool_store(&parent->child_error[slot].published, true);
    }
    __atomic_store_n(&parent->child_lock, 0, __ATOMIC_RELEASE);
}

static inline void nova_fiber_report_child_diag(NovaSpawnCtxBase* base,
                                                const char* msg, NovaThrowKind kind,
                                                void* reason_ptr, void* payload, NovaTypeId tid,
                                                NovaErrorChain* suppressed) {
    nova_fiber_report_child_bytes(base, msg, nova_fiber_c_error_meta(), kind, reason_ptr, payload, tid, suppressed);
}

static inline void nova_fiber_report_child_str(NovaSpawnCtxBase* base,
                                               nova_str msg, NovaThrowKind kind,
                                               void* reason_ptr, void* payload, NovaTypeId tid,
                                               NovaErrorChain* suppressed) {
    if (!base || !base->_nova_parent_scope) return;
    nova_fiber_report_child_bytes(base, nova_fiber_error_copy(msg), nova_fiber_error_meta(msg),
                                 kind, reason_ptr, payload, tid, suppressed);
}

/* 173.4 Ф.2(в): СТАРАЯ ФОРМА СОХРАНЕНА ШЕСТИАРГУМЕНТНОЙ: сигнатуры
 * рантайма не меняем — на них ссылается вкомпилированный шаблон оболочки
 * novac, который живёт в другом дереве и обновляется своей волной. */
static inline void nova_fiber_report_child_kinded(NovaSpawnCtxBase* base,
                                                   const char* msg,
                                                   NovaThrowKind kind,
                                                   void* reason_ptr,
                                                   void* payload,
                                                   NovaTypeId tid) {
    nova_fiber_report_child_diag(base, msg, kind, reason_ptr, payload, tid, NULL);
}

/* Plan 173.0 Ф.3 (A3.2/A3.3 — R1-guard): called by the worker loop right
 * after a remote child dies (MCO_DEAD), BEFORE routing its SpawnCtx buffer
 * back to the pool (runtime.c nova_spawn_pool_release call sites). If this
 * child recorded an error (child_error[slot].msg != NULL — written by
 * nova_fiber_report_child_kinded strictly before this point in the SAME
 * child fiber's execution: same thread, program order, no synchronization
 * needed), retain the ctx pointer in child_ctx[slot] instead of releasing
 * it — the Ф.3 decision-loop (nova_supervised_run_impl) needs it alive.
 *
 * R1 risk (§EXEC): if we released to the pool here, the buffer could be
 * handed to the NEXT nova_spawn_pool_acquire before the decision-loop reads
 * the retained ctx — the retained pointer would then alias a live,
 * differently-captured fiber's storage → silent corruption. This is the
 * ONLY point where that decision can be made (the ctx is about to be freed
 * or pooled either way, right here, right now).
 *
 * Returns true if retained (caller MUST skip nova_spawn_pool_release for
 * this ctx), false if the caller should release exactly as before (clean
 * completion, no parent scope, or no slot assigned — e.g. bootstrap/local
 * spawn, or the orphan detach path, neither of which sets a slot ≥ 0). */
static inline bool nova_scope_retain_or_release_child(NovaSpawnCtxBase* dead_ctx) {
    if (!dead_ctx || !dead_ctx->_nova_parent_scope || dead_ctx->_nova_parent_slot < 0) {
        return false;
    }
    NovaFiberQueue* parent = dead_ctx->_nova_parent_scope;
    int slot = dead_ctx->_nova_parent_slot;
    /* [221.1, park/wake TSan sweep]: take `child_lock` around the
     * read-decide-write below — the same spinlock nova_scope_grow_children
     * holds across its copy+swap of child_error[]/child_ctx[] and
     * nova_fiber_report_child_diag holds across its slot write. Without it
     * this thread's plain load of `parent->child_error` can straddle a
     * concurrent grow's pointer swap (a LATER sibling still spawning on the
     * parent's thread while THIS earlier child is already being swept on a
     * worker): the retain-store then lands in the about-to-be-orphaned old
     * child_ctx[] — the retained ctx silently vanishes for the decision
     * loop AND the buffer is neither pooled nor freed (the №173/№243
     * event-loss mechanism, one call site over). TSan-confirmed:
     * grow's `scope->child_error = new_err` vs this function's read. */
    int _cl_exp = 0;
    while (!__atomic_compare_exchange_n(
                &parent->child_lock, &_cl_exp, 1,
                false, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        _cl_exp = 0;
    }
    bool retain = !(slot >= parent->child_capacity || !parent->child_error
                    || parent->child_error[slot].msg == NULL);
    if (retain) {
        parent->child_ctx[slot] = (void*)dead_ctx;
    }
    __atomic_store_n(&parent->child_lock, 0, __ATOMIC_RELEASE);
    /* false: clean completion (or slot never grown) — normal release. */
    return retain;
}

/* Plan 173.0 Ф.3 (A3.4): forward-decl — defined in runtime.c, declared in
 * runtime.h which (like the 83.10.3 decls just below) is included AFTER
 * fibers.h in nova_rt.h. Needed by nova_supervised_run_impl's decision-loop
 * tail to release retained child ctx buffers back to their pool. */

/* [196.6 / D466 §6 class, 2026-07-13]: the ONE post-mortem sweep for a dead
 * remote child — retain-or-release the ctx, then RELEASE-decrement the parent
 * scope's pending_sweeps (see the field doc at NovaFiberQueue.pending_sweeps).
 * All worker-side dead-fiber sites MUST route through this helper (three in
 * runtime.c: _worker_main loop, worker cleanup drain, pump_scope) so the
 * scope owner's sweep-wait can pair with every sweep.
 *
 * Ordering contract:
 *  1. `parent` is SNAPSHOT before retain/release — a pool push overlays
 *     `_nova_parent_scope` with the freelist next pointer, so the field must
 *     not be re-read afterwards.
 *  2. The snapshot is safe to dereference until OUR decrement: the child's
 *     epilogue incremented pending_sweeps program-order-before its
 *     pending_remote release-decrement, so the owner cannot observe
 *     "all done" until this function's fetch_sub lands.
 *  3. fetch_sub is RELEASE — a retained `child_ctx[slot]` store must be
 *     visible to the owner's decision-loop (acquire wait) before it reads. */
static inline void nova_scope_sweep_dead_child(NovaSpawnCtxBase* dead_ctx) {
    if (!dead_ctx) return;
    NovaFiberQueue* parent_snapshot = dead_ctx->_nova_parent_scope;
    if (!nova_scope_retain_or_release_child(dead_ctx)) {
        nova_spawn_pool_release(dead_ctx, dead_ctx->_nova_pool_size);
    }
    if (parent_snapshot) {
        int owner = parent_snapshot->join_owner;
        (void)nova_aint_fetch_sub_release(&parent_snapshot->pending_sweeps);
        if (owner) nova_owner_notify((NovaOwnerTicket){0, owner, 0});
    }
}

/* Plan 83.10.3 (2026-05-26): forward-decls — runtime.h included AFTER
 * fibers.h in nova_rt.h. Forward-declare to allow use in fibers.h functions.
 * Returns -1 on main thread, worker id (>=0) on worker thread. */

/* Plan 83.10.3 (2026-05-26): pump current worker's deque/runnext for a fiber
 * belonging to scope q. If found and IDLE, resumes it inline (handles nested
 * supervised case where worker can't return to its main pickup loop while in
 * supervised_run_impl). If nothing found, blocks on UV_RUN_ONCE (woken by
 * nova_runtime_signal_main broadcast or timer). Defined in runtime.c.
 * forward-declared here because runtime.h comes AFTER fibers.h. */

/* Plan 83.10.3 (2026-05-26): helper — true when running on a worker thread.
 * Used in nova_supervised_run_impl to detect nested supervised case. */
static inline bool _nova_on_worker_thread(void) {
    return nova_runtime_current_worker_id() >= 0;
}

/* presume-cas-gate (221.1 №446/№447): array-based TLS hooks for
 * `nova_resume_fiber`, the flavor `nova_supervised_step` uses — its fibers
 * are addressed by `(queue, slot)` (parallel arrays: `fiber_fail_top[i]`,
 * `fiber_effect_snapshot[i]`, …), not by a `NovaSpawnCtxBase*` like the
 * three worker-side ctx-based sites (runtime.c — see
 * `_nova_resume_restore_ctx_tls` there). Bundled into a tiny on-stack
 * struct so `nova_resume_fiber`'s single `void* tls_ctx` parameter can
 * carry both `q` and the slot index `i`. */
typedef struct NovaStepTlsCtx {
    NovaFiberQueue* q;
    int             i;
} NovaStepTlsCtx;

static void _nova_resume_restore_step_tls(void* vctx) {
    NovaStepTlsCtx* c = (NovaStepTlsCtx*)vctx;
    NovaFiberQueue* q = c->q;
    int i = c->i;
    /* Switch fail-top + interrupt-top to fiber's saved chains. Outer
     * with-frames live on main-stack — must NOT be visible to code running
     * on fiber-stack (longjmp across mco-boundary = UB). */
    _nova_fail_top      = q->fiber_fail_top[i];
    _nova_interrupt_top = q->fiber_interrupt_top[i];
    /* Registry 221.1 №1988 (class): these two used to be left in TLS across
     * the resume; they point into this fiber's own stack, so the saved value
     * is the right one on any worker. */
    _nova_current_handler_iframe  = q->fiber_handler_iframe[i];
    _nova_active_finalizer_stack  = q->fiber_finalizer_stack[i];
    _nova_active_scope  = q;
    _nova_active_slot   = i;
    /* Plan 201 trace-per-fiber: point the active error-state pointer at
     * THIS fiber's own bucket (allocated once at slot-creation —
     * nova_fiber_spawn_into). Falls back to outer if somehow NULL
     * (defensive; should not happen post slot-creation). */
    if (q->fiber_error_state[i]) {
        _nova_error_state_p = q->fiber_error_state[i];
    }
    /* Per-fiber handler scoping: install fiber's saved handler-snapshot
     * before resume. Каждый fiber видит свои `with X = h` биндинги, не
     * handlers других fibers. */
    if (q->fiber_effect_snapshot[i]) {
        nova_effect_snapshot_restore(q->fiber_effect_snapshot[i]);
    }
}

static void _nova_resume_save_step_tls(void* vctx) {
    NovaStepTlsCtx* c = (NovaStepTlsCtx*)vctx;
    NovaFiberQueue* q = c->q;
    int i = c->i;
    /* Save fiber's current handler state back (с учётом изменений сделанных
     * fiber'ом во время выполнения — `with`-блоков push/pop). */
    if (q->fiber_effect_snapshot[i]) {
        nova_effect_snapshot_save(q->fiber_effect_snapshot[i]);
    }
    /* Save fiber's current fail/interrupt state back into its slot. */
    q->fiber_fail_top[i]      = _nova_fail_top;
    q->fiber_interrupt_top[i] = _nova_interrupt_top;
    q->fiber_handler_iframe[i]  = _nova_current_handler_iframe;
    q->fiber_finalizer_stack[i] = _nova_active_finalizer_stack;
}

/* Single round-robin pass: resume each live fiber in the queue ONCE.
 * Returns the number of still-live fibers after the pass.
 *
 * Per-fiber fail-frame switching: before resuming fiber i, save the current
 * (main or outer) `_nova_fail_top` and install fiber i's saved top. After
 * resume returns (yield or completion), save fiber i's current top back into
 * the queue and restore the outer top. This ensures throw protection chains
 * never cross fiber boundaries.
 */
static inline int nova_supervised_step(NovaFiberQueue* q) {
    nova_owner_pump();
    int alive = 0;
    /* Plan 22 Ф.3/Ф.4: lookup sched-state (если есть parked fiber'ы).
     * NULL значит никто не park'ился — старая логика unchanged. */
    NovaSchedState* sched_st = nova_sched_find_state(q);
    int _qcnt = __atomic_load_n(&q->count, __ATOMIC_ACQUIRE);
    for (int i = 0; i < _qcnt; i++) {
        mco_coro* co = q->fibers[i];
        if (co == NULL) continue;
        if (mco_status(co) == MCO_DEAD) {
            _nova_gc_remove_fiber_roots(co);
            mco_destroy(co);
            q->fibers[i]    = NULL;
            q->fiber_ctx[i] = NULL;  /* release SpawnCtx GC root */
            continue;
        }
        /* Plan 83.4.2 (2026-05-23) — A2 fix: under M:N, fiber spawned
         * через runtime_spawn_into попал в worker deque; codegen ставит
         * _nova_parent_scope = &queue (vs NULL для single-thread spawn).
         * Worker запустит mco_resume сам — main НЕ должен делать вторую
         * resume (двойной TIB-swap минiкоро corrupt'ит arena stack → access
         * violation в slot 0). Main скипает worker-owned fiber'ы; drain
         * exit-условие — pending_remote == 0 (worker decrement'ит). */
        if (q->fiber_ctx[i]) {
            NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)q->fiber_ctx[i];
            if (base->_nova_parent_scope) {
                alive++;  /* worker owns; count alive чтобы drain не exit'ил */
                continue;
            }
        }
        /* Plan 22 Ф.3/Ф.4 (D93): skip parked fiber'ы. Они resume'ятся
         * когда wake'нутся (callback timer'а либо cancel). Count alive++,
         * чтобы supervised_run не выходил оставив parked permanently.
         * Ф.7: bounds check на sched_st->capacity (может быть меньше
         * scope.count если sched_state alloc'нулся раньше grow'а).
         *
         * Plan 83-go-cmn Ф.2 (correction #4): parked[] is the cheap filter, but
         * the authority for "still waiting" is park_state==WAIT. A goready winner
         * clears parked[i] + sets fiber_state IDLE before dispatch; if we observe
         * the transient where parked[i] is still true but park_state==DISPATCHED,
         * the fiber is 'alive, requeue-in-flight' — count it alive but DO resume
         * it (fall through), since in bootstrap supervised_step IS the dispatcher.
         * Only park_state==WAIT means genuinely-parked → skip+count. */
        if (sched_st && i < nova_sched_cap_acq(sched_st) && nova_sched_parked_load(sched_st, i)
            && (nova_park_state_load(co) == NOVA_PARK_WAIT
                || nova_park_state_load(co) == NOVA_PARK_DESC)) {
            alive++;
            continue;
        }
        /* presume-cas-gate (221.1 №446/№447): THE single resume call — see
         * _worker_main (runtime.c) for the full rationale. supervised_step
         * runs under bootstrap (single thread, no concurrent resumer for
         * THESE fibers — worker-owned ones are already filtered above), so
         * the CAS trivially succeeds every time; it is still routed through
         * the SAME gate for structural uniformity (mn-coding-conventions.md
         * §0.5 — the invariant "no action over co outside a WON CAS" holds
         * by construction across ALL FOUR sites, not by "this call site
         * happens to be single-threaded" reasoning at one of them). */
        NovaStepTlsCtx step_ctx = { q, i };
        NovaResumeOutcome ro = nova_resume_fiber(co, &step_ctx,
            _nova_resume_restore_step_tls, _nova_resume_save_step_tls);
        if (!ro.owned) {
            /* Should not happen under bootstrap's single-thread guarantee;
             * defensive fallback — don't touch co, still count it alive so
             * the drain loop doesn't exit early. */
            alive++;
            continue;
        }
        /* Plan 83.4.5.7: state restore. DEAD если mco terminated, иначе
         * IDLE (готов к next resume). RELEASE-store видим через ACQUIRE-load
         * на следующий wake/resume. */
        if (ro.dead) {
            nova_fiber_state_store(co, NOVA_FIBER_STATE_DEAD);
        } else if (sched_st && i < nova_sched_cap_acq(sched_st) && nova_sched_parked_load(sched_st, i)
                   && (nova_park_state_load(co) == NOVA_PARK_WAIT
                       || nova_park_state_load(co) == NOVA_PARK_DESC)) {
            /* Fiber запарковался во время resume'а (WAIT/DESC). Its status is
             * PARKED or DESC -- nova_resume_fiber's tail made the move -- and
             * is left alone: a genuinely waiting fiber's status survives
             * until its waker's CAS takes it out. */
        } else {
            /* Ready: RUNNING -> IDLE, a CAS like every other move of the
             * word (a status that is not RUNNING is not this site's to
             * change, and is left as it is). */
            nova_fiber_state_cas(co, NOVA_FIBER_STATE_RUNNING, NOVA_FIBER_STATE_IDLE);
        }
        if (ro.dead) {
            _nova_gc_remove_fiber_roots(co);
            mco_destroy(co);
            q->fibers[i]    = NULL;
            q->fiber_ctx[i] = NULL;  /* release SpawnCtx GC root */
        } else {
            alive++;
        }
    }
    return alive;
}

/* Plan 22 Ф.5 (D92): drain implicit main-scope to quiescence without
 * re-throwing fiber errors. Detach-fiber'ы в top-level main могут
 * throw'нуть после main-body — но re-throw на main-flow (который
 * уже завершён) приведёт к abort. Семантика D50 «detach = fire-and-
 * forget» означает что такие throws logged but не abort'ят процесс.
 *
 * Если fiber-error appears — printf to stderr (диагностика), но
 * нормальный exit. */
/* [INV-GUARD: check-main-fiber-invariant.sh] The root main fiber is resumed
 * only by the main-thread pump;
 * it never migrates to a worker OS thread. Any change that lets this pump
 * dispatch the main fiber elsewhere must revisit the safety invariant in
 * spec/decisions/06-concurrency.md.
 * ─── 221.1 №1406: the main thread's blocking pump wait ────────────────────
 *
 * Every "all fibers parked — wait for an event" point on the main thread goes
 * through here. `_main_wake` (runtime.c) is uv_unref'd so that it never keeps
 * the loop alive by itself (evloop_close's UV_RUN_DEFAULT drain relies on
 * that). The price was that `uv_run(UV_RUN_ONCE)` on a loop with no other
 * referenced handle returns WITHOUT polling at all — the async that workers
 * send is then never serviced: a `nova_loop_defer_call` marshalled onto the
 * main loop (a worker fiber reading a stream accepted from a main-bound
 * listener — every server shape) sat in `_main_call_queue` forever while the
 * pump spun a core flat out; that was the second hang behind №1406 (probes
 * a3/b1/b2: the second connection's read never started once the listener had
 * closed). Holding a reference for the duration of the wait makes the loop
 * poll, so the pump sleeps in the kernel and ANY cross-thread poke —
 * fiber-done `nova_runtime_signal_main`, the bootstrap-wake poke, a deferred
 * close/call — ends the wait and gets its callback run. On a worker the loop
 * is the worker's own, whose wake handle is referenced already: no-op.
 *
 * `deadline_ns` (absolute monotonic ns, 0 = none) bounds the wait with a
 * timer, so a caller with periodic checks still gets control back. */
static inline int64_t time_monotonic_ns(void);
static void _nova_scope_deadline_wait_cb(uv_timer_t* h);
static inline void _nova_pump_wait_once(uv_loop_t* loop, int64_t deadline_ns) {
    bool held = nova_runtime_main_wake_hold(loop);
    if (deadline_ns == 0) {
        uv_run(loop, UV_RUN_ONCE);
    } else {
        int64_t remaining_ns = deadline_ns - time_monotonic_ns();
        if (remaining_ns <= 0) {
            uv_run(loop, UV_RUN_NOWAIT);
        } else {
            int64_t remaining_ms = remaining_ns / 1000000LL + 1;  /* round up, min 1 */
            uv_timer_t w;
            uv_timer_init(loop, &w);
            nova_timer_start_rel(&w, _nova_scope_deadline_wait_cb, (uint64_t)remaining_ms);
            uv_run(loop, UV_RUN_ONCE);
            uv_timer_stop(&w);
            uv_close((uv_handle_t*)&w, NULL);
            uv_run(loop, UV_RUN_NOWAIT);  /* release handle via NOWAIT pass */
        }
    }
    if (held) nova_runtime_main_wake_unhold();
}

/* The exit-time drain below keeps periodic duties (pre-exit dump, orphan-drain
 * grace), which used to run because the pump spun; with the pump now sleeping
 * it wakes at least this often for them. */
#define NOVA_DRAIN_TICK_NS (250LL * 1000000LL)

/* Rule V5 + V8 (the exit from main settles the detached fibers, runtime.c
 * nova_runtime_drain_orphans): declared here, before its one caller -- the
 * generated TU includes this header on its own, without runtime.h. */
void nova_runtime_main_epilogue_note(void);

/* D92: the main join consumes structural cancellation but leaves its
 * report in the queue. After the sweeps, compare both sources by D414
 * rank before deciding whether there is a failure to print. */
static inline const char* nova_main_drain_error_select(NovaFiberQueue* q, NovaFiberErrorMeta* meta) {
    NovaThrowKind kind = NOVA_THROW_USER;
    void* payload;
    NovaTypeId tid;
    NovaFiberErrorMeta message = nova_fiber_c_error_meta();
    const char* err = nova_scope_first_error_snapshot_message(q, &kind, &payload, &tid, &message);
    if (q->first_error && (!err ||
            nova_throw_kind_precedence(q->first_error_kind) >= nova_throw_kind_precedence(kind))) {
        err = q->first_error;
        message = q->first_error_message;
        kind = q->first_error_kind;
    }
    *meta = message;
    return kind == NOVA_THROW_CANCEL ? NULL : err;
}

static inline nova_str nova_main_drain_error_str(NovaFiberQueue* q) {
    NovaFiberErrorMeta meta;
    const char* err = nova_main_drain_error_select(q, &meta);
    return nova_fiber_error_message(err, meta);
}

static inline const char* nova_main_drain_error(NovaFiberQueue* q) {
    NovaFiberErrorMeta meta;
    return nova_main_drain_error_select(q, &meta);
}

static inline void nova_print_drained_error(const char* prefix, nova_str error) {
    if (!error.ptr) return;
    fputs(prefix, stderr);
    fwrite(error.ptr, 1, (size_t)error.len, stderr);
    fputc('\n', stderr);
}

static inline nova_str nova_orphan_drain_error_str(NovaFiberQueue* q) {
    if (q->first_error) return nova_fiber_error_message(q->first_error, q->first_error_message);
    NovaThrowKind kind;
    void* payload;
    NovaTypeId tid;
    NovaFiberErrorMeta message = nova_fiber_c_error_meta();
    const char* err = nova_scope_first_error_snapshot_message(q, &kind, &payload, &tid, &message);
    return nova_fiber_error_message(err, message);
}

static inline void nova_supervised_drain_main_scope(NovaFiberQueue* q) {
    /* Rule V5 + V8: this drain is the epilogue of main (its only caller,
     * emit_main_wrapper) -- main is returning. The orphan drain that
     * follows settles the detached fibers under the exit grace
     * (runtime.c, nova_runtime_drain_orphans); the orphan-stop machinery
     * below is no longer on the road to the exit, it serves a user's
     * runtime.drain_orphans() made from a fiber. */
    nova_runtime_main_epilogue_note();
    /* [221.1 #791] PRE-EXIT WATCHDOG. This fence had NO watchdog and no state
     * dump at all, while `nova_supervised_run_impl`'s twin loop has both --
     * and that asymmetry is why #791 read for weeks as "the process simply
     * does not exit", with not one diagnostic line. Measured 2026-08-31: a
     * polaris server whose /shutdown handler cancels its own governing token
     * spins here forever on remote=1, and the wired-in 656 dump produced
     * ZERO output, because it is wired into the supervised loop, not into
     * this one.
     *
     * WHY THIS ONE FIRES UNCONDITIONALLY, unlike the supervised twin. There
     * the dump is gated on `nova_runtime_has_stuck_fibers()`, and rightly so:
     * a supervised scope waiting on pending_remote is the ordinary shape of a
     * healthy long-lived server parked in uv_accept. HERE it is not -- main
     * has already finished and this is the last fence before exit, so waiting
     * without end is always wrong. The gate would also be actively harmful:
     * `has_stuck_fibers` is documented (a few hundred lines below, at the 656
     * site) as BLIND to a child that never started -- no coroutine, no slot --
     * which is exactly the leading candidate for #791.
     *
     * DIAGNOSTIC ONLY: it dumps once and keeps waiting. No behaviour changes,
     * nothing is aborted; a hang stays a hang, but stops being a silent one.
     * Threshold: the same NOVA_WATCHDOG_DUMP_SECS knob (0 = off), default 10s
     * -- healthy programs do not spend ten seconds at this fence. */
    uint64_t _pxwd_start = uv_hrtime();
    bool     _pxwd_fired = false;
    int      _pxwd_secs  = 10;
    /* [221.1 #791] ORPHAN-DRAIN STOP. Owner's decision 2026-09-01: do not
     * touch `detach` semantics, give the orphan drain its own stopping path.
     *
     * WHAT IS ACTUALLY STUCK, measured rather than assumed. The child that
     * holds this drain is a detached fiber spinning in a retry loop: the
     * worker enters `mco_resume` and never returns (a probe logs the call
     * going in and no line coming out), the dump reads `mco_status=2` which
     * is MCO_RUNNING, and CPU time grows ~2.4s per 2.4s -- one core flat out.
     * Such a fiber NEVER parks, so it registers no stop_cb and the cancel
     * fan-out has nothing to hand it; the first version of this fix aimed
     * exactly that fan-out and changed nothing, which is how the loop was
     * found. The one path left is the `cancel_requested` check at its
     * safepoints, which consults the fiber's OWN `_nova_parent_scope` -- and
     * for a detached fiber that scope IS this orphan scope, on which nobody
     * ever set the flag. `nova_scope_deliver_cancel` sets it (and wakes the
     * parked ones too, so both shapes are covered by one call).
     *
     * NOT a change to `detach` semantics: the flag is set by the RUNTIME at
     * process exit, never by a user token, and only on the orphan scope --
     * `q` must BE that scope, so main's own drain is untouched.
     *
     * THE TRADE, STATED: a detached fiber that legitimately needs more than
     * the grace period of uninterrupted work at process exit will be asked to
     * cancel. A permanent spin and slow work look identical from here -- one
     * running fiber -- so it is a knob, not a guess: NOVA_ORPHAN_DRAIN_GRACE_SECS,
     * default 10s, 0 restores the previous wait-forever. Separate from
     * NOVA_WATCHDOG_DUMP_SECS on purpose: turning the dump off must not turn
     * the fix off. The window runs from the last CHANGE of `remote`, so a
     * scope whose children keep completing keeps resetting it. */
    const bool _ods_is_orphan = (q == (NovaFiberQueue*)nova_runtime_orphan_scope());
    int      _ods_secs   = 10;
    {
        const char* _ods_env = nova_env_read("NOVA_ORPHAN_DRAIN_GRACE_SECS");
        if (_ods_env && _ods_env[0]) {
            int _v = atoi(_ods_env);
            if (_v >= 0) _ods_secs = _v;
        }
        nova_env_release(_ods_env);
    }
    /* [reg 2001, owner word 2026-11-20: the hub must exit without a pre-exit
     * dump within 10s] The periodic orphan stop above waits `grace` (default
     * 10s) from the last CHANGE of remote, while the watchdog dump fires at
     * the same 10s boundary from drain entry — so a drain that cancels at the
     * boundary dumps even though it then completes. Ask cancellable children
     * to unwind early: once the exit drain has been stuck for 1s, deliver the
     * orphan cancel immediately. Parked pipe/channel/sync children then
     * unwind and pending_remote reaches 0 well inside the watchdog window.
     * The 10s periodic stop stays as the fallback for late parks. This is a
     * deliberate narrowing of the #791 exit grace for the orphan drain by the
     * owner's word; NOVA_ORPHAN_EARLY_CANCEL_MS=0 restores the previous
     * grace-only behaviour. */
    int      _ods_early_ms = 1000;
    {
        const char* _ods_early_env = nova_env_read("NOVA_ORPHAN_EARLY_CANCEL_MS");
        if (_ods_early_env && _ods_early_env[0]) {
            int _v = atoi(_ods_early_env);
            if (_v >= 0) _ods_early_ms = _v;
        }
        nova_env_release(_ods_early_env);
    }
    uint64_t _ods_first = uv_hrtime();
    bool     _ods_early_done = false;
    uint64_t _ods_mark = uv_hrtime();
    int      _ods_last = -1;
    /* [221.1 #2046, owner word 2026-11-28] ORPHAN-DRAIN GIVE-UP. The stops
     * above only reach fibers that can observe the cancel (a safepoint, a
     * registered stop_cb); a detached fiber blocked in a raw extern "C"
     * call, or one lost to a scheduling race, never does — and the drain
     * then waits forever (carrier: hub_test wide run, 40/40 green, dump
     * `pre-exit-drain-10s-remote-4`, zero pending handles on the stuck
     * fibers). Owner's semantics: progress = the remote count DECREASING;
     * if it has not decreased for NOVA_ORPHAN_DRAIN_GIVEUP_SECS seconds
     * (default 60; 0 restores wait-forever), print a loud stderr line,
     * write a final state dump through the existing watchdog path and end
     * the process with 70 (EX_SOFTWARE) via nova_process_exit_now — a plain
     * break would only move the hang into nova_runtime_shutdown's worker
     * join, which a fiber stuck inside mco_resume never lets finish. The
     * real main exit code is not computed yet at this point (the drain runs
     * before main returns), so the give-up code is fixed and loud instead.
     * Gated on the ORPHAN scope like the stops above: main's own scope has
     * structured children and keeps its existing semantics. */
    static int _gu_secs = -1;   /* parsed once; the drain runs on main only */
    if (_gu_secs < 0) {
        const char* _gu_env = nova_env_read("NOVA_ORPHAN_DRAIN_GIVEUP_SECS");
        int _v = (_gu_env && _gu_env[0]) ? atoi(_gu_env) : 60;
        nova_env_release(_gu_env);
        _gu_secs = (_v >= 0) ? _v : 60;
    }
    uint64_t _gu_mark = uv_hrtime();
    int      _gu_last = -1;
    {
        const char* _pxwd_env = nova_env_read("NOVA_WATCHDOG_DUMP_SECS");
        if (_pxwd_env && _pxwd_env[0]) {
            int _v = atoi(_pxwd_env);
            if (_v >= 0) _pxwd_secs = _v;
        }
        nova_env_release(_pxwd_env);
    }
    for (;;) {
        int alive = nova_supervised_step(q);
        if (alive == 0) {
            /* Plan 44.5 Layer 5: local done — но могут быть remote
             * fiber'ы running на workers. Wait для них. */
            int remote = (int)nova_aint_load(&q->pending_remote);
            if (remote == 0) break;
            /* [221.1 #2046] give-up check — see the banner at the top. */
            if (_ods_is_orphan && _gu_secs > 0) {
                if (remote != _gu_last) {
                    _gu_last = remote;          /* progress: re-arm */
                    _gu_mark = uv_hrtime();
                } else if ((uv_hrtime() - _gu_mark) / 1000000000ULL
                           >= (uint64_t)_gu_secs) {
                    fprintf(stderr,
                        "nova: pre-exit orphan drain: %d detached fiber(s) still "
                        "running after %ds without progress — giving up, exit 70 "
                        "(EX_SOFTWARE); NOVA_ORPHAN_DRAIN_GIVEUP_SECS=0 restores "
                        "wait-forever; state dump follows\n",
                        remote, _gu_secs);
                    fflush(stderr);
                    char _gu_buf[80];
                    snprintf(_gu_buf, sizeof(_gu_buf),
                             "pre-exit-giveup-remote-%d", remote);
                    nova_runtime_dump_state(_gu_buf);
                    nova_process_exit_now(70);
                }
            }
            /* [221.1 #791] orphan-drain stop -- see the banner above.
             * [item 19 root 2] the stop used to fire ONCE. A fiber that
             * parks in a worker scope AFTER that single fan-out walk (it
             * was between operations, or its blocking op registered its
             * pending stop_cb a moment later) is never asked again: the
             * op-entry cancel check covers pipe ops (they consult
             * _nova_parent_scope == the orphan scope), but a channel
             * waiter entered after the cancel only consults the WORKER
             * scope's cancel_requested, which nobody ever sets — the
             * fiber parks forever and pending_remote never reaches 0
             * (repro_child_pipes live dump: orphan cancel_req=1
             * pending_remote=1, worker slot parked with a live stop_cb
             * that nobody invoked). The stop is therefore now PERIODIC:
             * re-deliver every grace period while remote is stuck.
             * deliver_cancel is safe to repeat — stop_cbs are CAS/idempotent
             * guarded and spurious wakes are absorbed by park predicates. */
            if (_ods_is_orphan && _ods_secs > 0) {
                if (!_ods_early_done && _ods_early_ms > 0
                    && (uv_hrtime() - _ods_first) / 1000000ULL
                       >= (uint64_t)_ods_early_ms) {
                    _ods_early_done = true;
                    nova_scope_cancel_request(q, NULL, NOVA_CANCEL_CAUSE_ORPHAN_STOP);
                }
                if (remote != _ods_last) {
                    _ods_last = remote;
                    _ods_mark = uv_hrtime();
                } else if ((uv_hrtime() - _ods_mark) / 1000000000ULL
                           >= (uint64_t)_ods_secs) {
                    _ods_mark = uv_hrtime();   /* re-arm: fire again next period */
                    nova_scope_cancel_request(q, NULL, NOVA_CANCEL_CAUSE_ORPHAN_STOP);
                }
            }
            /* [221.1 #791] see the banner at the top of this function. */
            if (!_pxwd_fired && _pxwd_secs > 0) {
                uint64_t _pxwd_now = uv_hrtime();
                if ((_pxwd_now - _pxwd_start) / 1000000000ULL >= (uint64_t)_pxwd_secs) {
                    _pxwd_fired = true;
                    char _pxwd_buf[80];
                    snprintf(_pxwd_buf, sizeof(_pxwd_buf),
                             "pre-exit-drain-%ds-remote-%d", _pxwd_secs, remote);
                    nova_runtime_dump_state(_pxwd_buf);
                }
            }
            _nova_pump_wait_once(nova_current_loop(),
                                 time_monotonic_ns() + NOVA_DRAIN_TICK_NS);  /* №1406 */
            continue;
        }
        int parked = nova_sched_count_parked(q);
        if (parked > 0 && parked == alive) {
            _nova_pump_wait_once(nova_current_loop(),
                                 time_monotonic_ns() + NOVA_DRAIN_TICK_NS);  /* №1406 */
        }
    }
    /* [196.6 / D466 §6 class]: wait for worker-side sweeps of this scope's
     * remote children (see pending_sweeps field doc / supervised_run_impl
     * tail). The orphan scope is static, but drain is also the pre-exit
     * fence — keep the sweep/ctx-pool accounting symmetric. */
    {
        while (nova_aint_load(&q->pending_sweeps) > 0) {
            uv_run(nova_current_loop(), UV_RUN_NOWAIT);
            if (nova_aint_load(&q->pending_sweeps) > 0) {
                uv_sleep(1);
            }
        }
    }
    nova_sched_drop_state(q);
    /* [221.1 #2050] this drain delivers the scope cancel itself (the
     * orphan stops above); the latch those deliveries counted on the
     * owner's slot must not outlive the drain. */
    nova_scope_release_pre_cancel(q);
    if (_ods_is_orphan) {
        nova_print_drained_error("nova: detach-fiber error after main: ", nova_orphan_drain_error_str(q));
    } else {
        nova_print_drained_error("nova: main scope error: ", nova_main_drain_error_str(q));
    }
    q->count = 0;
}

/* ─── Plan 174 (D349): scope-deadline helpers ─── */

/* Forward-decl: monotonic-ns clock (defined below, after the scheduler). */
static inline int64_t time_monotonic_ns(void);

/* Combine two absolute-ns deadlines treating 0 as "no deadline". Result =
 * the earliest (tightest) non-zero point. An inner scope can only TIGHTEN an
 * inherited deadline, never extend it (план 173 §3a). */
static inline int64_t nova_deadline_combine(int64_t a, int64_t b) {
    if (a == 0) return b;
    if (b == 0) return a;
    return a < b ? a : b;
}

/* ─── Vela В5: the cancel of a scope is a FLAG, and one function raises it ──
 *
 * nova_scope_cancel_request is the single site in the runtime that publishes
 * a scope's cancel and walks the scope for it. The sites that used to call
 * the delivery themselves now only ASK, naming the cause:
 *
 *   token (nova_cancel_token_cancel_reason)  -- through the thin
 *       nova_scope_deliver_cancel wrapper, under the token's cancel lock;
 *   deadline (the join loop's gate)           -- the scope's own deadline;
 *   ancestor (the join loop's propagation gate, twice: the first request and
 *       its 20 ms re-ask)                    -- an enclosing scope's cancel;
 *   orphan stop (the implicit main-scope drain, twice: the early stop and
 *       its periodic re-ask) -- a detached scope at the process's exit.
 *
 * What each of those sites does with the flag: the join loop's gates read
 * `q->cancel_requested` first and skip the request while it is already
 * raised by a token (the deadline must not overwrite a token's reason: the
 * earliest wins), and the ancestor gate re-asks only while the scope still
 * has live children. The children themselves are not acted upon by the
 * sites at all: a RUNNING fiber notices the flag at its own cooperative
 * check, and a WAITING one is released by the walk inside this one
 * function -- that walk is the flag's delivery, not a second cancel.
 *
 * The walk is repeated on every request (it was, before, on every site):
 * a fiber that registers its wait after one walk is reached by the next
 * request, and the requests of the drain and of the ancestor gate are
 * periodic for exactly that reason ([221.1 #791], [item 19 root 3]). That
 * repeat is the part of rule В5 the core cannot finish alone: it goes away
 * when every primitive's wait reads the scope's flag at its own entry
 * (the primitives are migrated by their own threads); until then a request
 * is idempotent -- stop_cbs are CAS-guarded and a spurious wake is absorbed
 * by every park predicate. */
static inline void nova_scope_cancel_request(NovaFiberQueue* q, void* reason_ptr,
                                             NovaCancelCause cause) {
    (void)cause;
    if (!q) return;
    /* Reason first, flag second -- same order and reason as the
     * bound-scope branch of nova_cancel_token_cancel_reason above. */
    q->cancel_reason_ptr = reason_ptr;
    nova_abool_store(&q->cancel_requested, true);
    nova_sched_cancel_all_pending(q);
    nova_scope_cancel_wake_all(q);
    {
        nova_runtime_cancel_worker_fibers(q);
    }
    _nova_cancel_via_driver(q);
    /* Plan 221.1 №165: a direct (non-`spawn`) blocking op written straight
     * in q's OWN body is NOT one of q's registered children — it parks
     * under the OWNER's real ambient (owner_scope,owner_slot), which the
     * three broadcasts above never touch (they only walk q's OWN
     * fibers[]/sched-state). Reach it explicitly: whatever op is currently,
     * validly registered at that slot (if any — safe no-op otherwise) gets
     * its stop_cb invoked exactly like it would if OWNER's own real scope
     * had been cancelled. This is what makes `supervised(cancel: tok) { …
     * accept() … }` (no inner `spawn`) actually interruptible — see D439
     * amendment / [M-supervised-cancel-no-interrupt-parked-accept]. */
    /* [221.1 #2050] BEFORE the slot cancel, and that order is the fix: the
     * latch is counted under the owner's lock, then the slot is read. A
     * wait registering on that slot publishes its stop_cb first and reads
     * the latch under the same lock second — whichever side runs second
     * sees the other: the slot cancel finds the registered op, or the
     * registration finds the latch and interrupts itself
     * (nova_sched_register_pending). Armed only AFTER the slot read — the
     * pre-fix shape, which had no latch at all — the request fell into
     * the gap between the two whenever the body was between waits, and
     * the next wait blocked for its full term. */
    nova_scope_arm_pre_cancel(q);
    nova_sched_cancel_pending_slot(q->owner_scope, q->owner_slot);
    /* №398 (D442 amendment; same marker as above — one bug, two backends):
     * the broadcast above only reaches `nova_sched_register_pending`-style
     * ops (net.c: accept/read/write/connect). A direct-body `Time.sleep`
     * uses the driver instead. Target the same parking queue and slot. */
    _nova_cancel_via_driver_slot(q->owner_scope, q->owner_slot);
}

/* The token's form of the request: the bound scope of a cancelled token.
 * Kept as the name the token path reads by; it adds nothing to the request. */
static inline void nova_scope_deliver_cancel(NovaFiberQueue* q, void* reason_ptr) {
    nova_scope_cancel_request(q, reason_ptr, NOVA_CANCEL_CAUSE_TOKEN);
}

/* Plan 174 (D349): typed `TimeoutError` throw hook. Assigned by codegen in
 * main() when the user program references `TimeoutError`. When NULL —
 * string-fallback throw is used (production-safe; outer fail-frame still
 * catches). Carries the exceeded deadline point (absolute monotonic ns).
 * NB: НЕ путать с ретрактнутым CleanupTimeoutError (D192-ретракт, Plan 173
 * Ф.5 п.2) — тот был про cleanup-бюджет ресурса и удалён; этот — про
 * scope-дедлайн supervised(deadline:/timeout:) и живёт. */
extern void (*_nova_throw_scope_timeout_fn)(int64_t deadline_ns);

static inline void nova_throw_scope_timeout(int64_t deadline_ns) {
    if (_nova_throw_scope_timeout_fn) {
        _nova_throw_scope_timeout_fn(deadline_ns);
        /* unreachable — fn does not return on the throw path */
    }
    /* Fallback: plain string throw (USER kind). Prefix is the recognized
     * marker; `with Fail` still catches and propagates. */
    nova_throw(nova_str_from_cstr("supervised-timeout: scope deadline exceeded"));
    /* unreachable */
}

/* Plan 174 (D349): no-op timer cb for the scope-deadline bounded wait. */
static void _nova_scope_deadline_wait_cb(uv_timer_t* h) { (void)h; }

/* UV_RUN_ONCE bounded by the scope deadline so the drain loop wakes at the
 * deadline even when every fiber is parked on a far-future timer (e.g.
 * `spawn { Time.sleep(10_000) }` under a 1s deadline). Mirrors the proven
 * armed-stack-timer + UV_RUN_ONCE pattern of the main-flow Time.sleep loop.
 * deadline_ns==0 → plain UV_RUN_ONCE (byte-identical to legacy behaviour). */
static inline void _nova_scope_deadline_run_once(int64_t deadline_ns) {
    /* Deadline already passed → NOWAIT (don't block; pump ready events so
     * cancellation close_cbs can complete and fibers drain). The wait itself,
     * and the main-wake hold that makes it sleep instead of spin, live in
     * `_nova_pump_wait_once` (221.1 №1406). */
    _nova_pump_wait_once(nova_current_loop(), deadline_ns);
}

/* ─── Plan 221.1 №165: early-armed scope-deadline timer ───────────────────
 *
 * nova_supervised_run_impl's OWN deadline gate (`_dl_ns`/`_dl_fired` above)
 * only runs once the join loop starts — i.e. strictly AFTER every body
 * statement has already executed. If the owner is itself parked in a direct
 * (non-`spawn`) blocking op somewhere in the body (D439), that gate never
 * gets a chance to run until the op returns on its own — the `timeout:`/
 * `deadline:` is silently ignored for the whole body-execution window. This
 * timer, armed at scope entry (mirrors the brief's "arm a libuv timer on
 * scope entry" mechanic), closes that gap: it fires independently, on the
 * scope's own worker loop, and delivers the SAME nova_scope_deliver_cancel
 * a late-firing join-loop gate would — which (via owner_scope/owner_slot,
 * see field doc + nova_sched_cancel_pending_slot above) now also reaches a
 * direct body op.
 *
 * Lifetime / GC-safety (deliberately does NOT reference `q` — see the
 * design note this replaces a chain-walking coroutine-local-state
 * mechanism that would have needed touching the codegen-mirrored
 * NovaSpawnCtxBase/SpawnCtx_N layout; this is a narrower, additive-only
 * alternative): the timer's own payload is a SEPARATE heap block
 * (`NovaEarlyDl`) holding only a plain (owner_scope,owner_slot) VALUE
 * copy — never a pointer back into `q`'s stack frame. `owner_scope` is by
 * construction something that outlives `q` (the scope that owns/resumes
 * the coroutine currently running q's body), so referencing it after `q`
 * itself is gone (e.g. `q`'s body threw a genuine, unrelated error and
 * unwound past the normal disarm call below — this codebase has no C++-
 * style unconditional destructors, and wrapping the ENTIRE body in a new
 * try/finally purely to guarantee disarm was judged a materially higher-
 * risk change to emit_supervised than accepting this narrow residual: see
 * window report) leaves the timer armed until it fires. The behavioural
 * residual should a path without exit lines still orphan one is a late,
 * spurious nova_sched_cancel_pending_slot call against whatever the SAME
 * coroutine's owner_slot holds at the (bounded, ≤ the user's own deadline)
 * time the orphaned timer eventually fires — self-correcting if it lands on
 * a genuinely-parked, unrelated op (predicate re-check/re-park, same as any
 * other spurious wake) and a memory-safe no-op if the slot is idle.
 * Single-fire is CAS-guarded (`fired`) against a racing normal disarm.
 *
 * [221.1 №376] OWNERSHIP IS SPLIT IN TWO HALVES, because the two sides
 * have irreconcilable lifetime rules:
 *
 *  - `NovaEarlyDl` (this struct, collectable `nova_alloc`): the SEMANTIC
 *    state. Codegen reads it after the handle is already closed —
 *    `nova_scope_early_deadline_fired` runs AFTER
 *    `nova_scope_disarm_early_deadline` on the timed-out tail path — so
 *    no C-side free point exists; the collector reclaims it once the
 *    owning frames die. (№165 tried collectable-with-embedded-handle:
 *    the libuv-facing pointers then live only in memory Boehm does not
 *    scan — the loop's timer heap, the malloc'd deferred-close queue —
 *    and the collector could reclaim a live handle.)
 *
 *  - `NovaEarlyDlTimer` (uncollectable `nova_alloc_uncollectable`): the
 *    LIBUV-FACING half, `uv_timer_t` + back-pointer. Uncollectable blocks
 *    are Boehm-scanned roots, so `dl` stays reachable for as long as any
 *    loop-side path (timer heap, deferred close) can still touch it; the
 *    block is freed exactly once, by its own close callback. Exactly one
 *    `uv_close` is issued per timer: the CAS winner on `fired` owns the
 *    teardown (disarm routes it, possibly cross-thread; the fire path
 *    closes inline on its own loop).
 *
 * Loop affinity (the №376 root cause): the timer is armed on the loop of
 * the worker running the fiber at scope entry, but work-stealing may
 * migrate the fiber before the body exits, so the disarm can run on a
 * DIFFERENT thread. `uv_timer_stop`/`uv_close` from a foreign thread are
 * libuv UB (they race the owning loop's timer-heap mutation — SIGSEGV
 * here or in the next unrelated loop op, Canopus hub defect 376); like
 * every other runtime timer (`_nova_sleep_stop_cb` Plan 83.10.2,
 * `Nova_Time_after`, `nvchan_after_cancel`) the teardown is routed to the
 * owning loop via `nova_loop_defer_close` on a genuine mismatch.
 * `uv_close` on a timer implies `uv_timer_stop` (uv__timer_close), so no
 * explicit stop is issued on either path. */
typedef struct NovaEarlyDlTimer NovaEarlyDlTimer;

typedef struct {
    NovaFiberQueue*  owner_scope;
    int              owner_slot;
    int64_t          deadline_ns;
    nova_atomic_int  fired;        /* 0=armed; CAS 0->1 claims the single
                                     * fire-or-disarm teardown. */
    void*            saved_block;  /* [221.1 №2184] the owner slot's previous
                                     * armed block (nesting); restored by
                                     * nova_scope_disarm_early_deadline. */
    NovaEarlyDlTimer* tb;          /* libuv-facing half, see above */
} NovaEarlyDl;

struct NovaEarlyDlTimer {
    uv_timer_t    timer;           /* MUST stay the first member: uv_close's
                                     * close_cb receives &timer and frees the
                                     * whole block through that same address. */
    NovaEarlyDl*  dl;              /* semantic half (collectable); keeps it
                                     * GC-reachable while any loop-side path
                                     * can still touch the handle. */
};

/* [221.1 №376] the close callback frees ONLY the libuv-facing half, on
 * the loop thread that owns the handle — the one place where freeing is
 * provably safe (libuv guarantees no further callback on the handle after
 * uv_close completes, and exactly one uv_close is issued per timer, by
 * the CAS winner on `dl->fired`). The semantic half (`NovaEarlyDl`) is
 * collectable and may still be read afterwards by codegen
 * (`nova_scope_early_deadline_fired` runs after the disarm) — freeing it
 * here was the №165 use-after-free. */
static void _nova_early_dl_close_cb(uv_handle_t* h) {
    nova_free_uncollectable((NovaEarlyDlTimer*)h);
}

/* libuv timers use millisecond ticks. Round the delay up and verify the
 * absolute deadline again in the callback before interrupting the owner. */
static inline uint64_t _nova_early_dl_delay_ms(int64_t remaining_ns) {
    if (remaining_ns <= 0) return 0;
    return (uint64_t)(remaining_ns / 1000000LL) +
           (uint64_t)(remaining_ns % 1000000LL != 0);
}

static void _nova_early_dl_timer_cb(uv_timer_t* h) {
    /* Runs on the loop that owns the handle — the only thread ever allowed
     * to touch it besides a loop-routed disarm (№376). */
    NovaEarlyDl* dl = ((NovaEarlyDlTimer*)h)->dl;
    int64_t remaining_ns = dl->deadline_ns - time_monotonic_ns();
    if (remaining_ns > 0) {
        nova_timer_start_rel(h, _nova_early_dl_timer_cb, _nova_early_dl_delay_ms(remaining_ns));
        return;
    }
    int32_t expect = 0;
    if (__atomic_compare_exchange_n(&dl->fired, &expect, 1, 0,
                                     __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        /* [221.1 №2060] count the interrupt BEFORE it is delivered: the direct
         * wait of the block's own body (if one is parked there) compares
         * this count against the mark it took at entry and, on a change,
         * ends with a CANCEL throw instead of returning as if it completed
         * (D442 "Границы"). */
        nova_sched_arm_deadline_interrupt(dl->owner_scope, dl->owner_slot);
        nova_sched_cancel_pending_slot(dl->owner_scope, dl->owner_slot);
        /* №398 (same gap as nova_scope_deliver_cancel — see
         * _nova_cancel_via_driver_slot's doc comment): the call above only
         * reaches net.c-style ops registered via nova_sched_register_pending.
         * Reach driver sleeps by parking queue and slot too. This makes
         * `supervised(timeout:/deadline:) { Time.sleep(...) }` (no `spawn`)
         * actually interruptible while the M:N driver is running — under
         * bootstrap/single-thread (driver not started) `Time.sleep` takes
         * the legacy libuv path instead, which nova_sched_cancel_pending_slot
         * alone already handles (pre-existing #165 coverage). */
        _nova_cancel_via_driver_slot(dl->owner_scope, dl->owner_slot);
        /* Teardown owned by this path (CAS won): close on our own loop.
         * uv_close implies uv_timer_stop (uv__timer_close). */
        uv_close((uv_handle_t*)&((NovaEarlyDlTimer*)h)->timer,
                 _nova_early_dl_close_cb);
    }
    /* CAS lost: nova_scope_disarm_early_deadline claimed the teardown and
     * routed exactly one uv_close to this loop (possibly via the deferred
     * queue) — a second uv_close here would trip libuv's !closing assert.
     * If this callback re-armed above before the deferred close lands, the
     * deferred uv_close simply stops the re-armed timer. */
}

/* Arms the early-deadline timer for `q` (no-op, returns NULL, when `q` has
 * no deadline). Call once, at scope entry, AFTER `q->deadline_ns` has its
 * final (inherited + locally combined) value. Returns the opaque handle to
 * pass to nova_scope_disarm_early_deadline; also stored on `q` itself
 * (`q->early_deadline_timer`) purely for callers that prefer reading it
 * back off the scope. */
static inline void* nova_scope_arm_early_deadline(NovaFiberQueue* q) {
    if (!q || q->deadline_ns == 0) return NULL;
    /* [221.1 №376] two halves: `dl` collectable (codegen reads it after
     * close — see _nova_early_dl_close_cb), `tb` uncollectable (Boehm-
     * scanned root, so `dl` stays reachable while the handle lives in
     * libuv/deferred-close memory the collector does not scan). */
    NovaEarlyDl* dl = (NovaEarlyDl*)nova_alloc(sizeof(NovaEarlyDl));
    NovaEarlyDlTimer* tb = (NovaEarlyDlTimer*)nova_alloc_uncollectable(sizeof *tb);
    tb->dl = dl;
    dl->tb = tb;
    dl->owner_scope = q->owner_scope;
    dl->owner_slot  = q->owner_slot;
    dl->deadline_ns = q->deadline_ns;
    nova_aint_init(&dl->fired, 0);
    uv_timer_init(nova_current_loop(), &tb->timer);
    int64_t remaining_ns = q->deadline_ns - time_monotonic_ns();
    uint64_t remaining_ms = _nova_early_dl_delay_ms(remaining_ns);
    nova_timer_start_rel(&tb->timer, _nova_early_dl_timer_cb, remaining_ms);
    q->early_deadline_timer = dl;
    /* [221.1 №2184] publish BEFORE any wait of the body can run: from here
     * the block's direct waits see `fired` whether or not the timer found
     * them parked at the deadline. */
    nova_sched_dl_block_push(dl->owner_scope, dl->owner_slot, dl, &dl->saved_block);
    return dl;
}

/* Read before disarming: only the timer callback can have claimed it yet. */
static inline nova_bool nova_scope_early_deadline_fired(void* handle) {
    NovaEarlyDl* dl = (NovaEarlyDl*)handle;
    return dl && nova_aint_load(&dl->fired) != 0;
}

/* Disarms a timer armed by nova_scope_arm_early_deadline (no-op on NULL, or
 * if the timer already fired — its own callback already closed itself).
 * Call right after the body finishes, BEFORE nova_supervised_run(_cancel):
 * from that point on, nova_supervised_run_impl's own (already-correct,
 * join-loop) deadline gate takes over for registered children, and the
 * owner is no longer executing direct body statements this timer exists to
 * protect. */
static inline void nova_scope_disarm_early_deadline(void* handle) {
    if (!handle) return;
    NovaEarlyDl* dl = (NovaEarlyDl*)handle;
    int32_t expect = 0;
    if (__atomic_compare_exchange_n(&dl->fired, &expect, 1, 0,
                                     __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        /* [221.1 №376] loop affinity: the fiber may have been stolen to a
         * different worker since the arm, and uv_timer_stop/uv_close from a
         * foreign thread are libuv UB (they corrupt the owning loop's timer
         * heap — the Canopus hub SIGSEGV class). Route the close to the
         * owning loop on a genuine mismatch, exactly like
         * _nova_sleep_stop_cb (Plan 83.10.2) / nvchan_after_cancel. The
         * explicit uv_timer_stop the old code issued is redundant: uv_close
         * on a timer stops it (uv__timer_close). `tb` is uncollectable and
         * freed only by the close callback this call routes, so it is alive
         * here even if the fire path already lost its CAS. */
        uv_timer_t* t = &dl->tb->timer;
        if (nova_current_loop() == t->loop) {
            uv_close((uv_handle_t*)t, _nova_early_dl_close_cb);
        } else {
            nova_loop_defer_close(t->loop, (uv_handle_t*)t,
                                  _nova_early_dl_close_cb);
        }
    }
    /* [221.1 №2184] retract on EVERY exit of the body (normal, early return,
     * thrown) -- a `fired` block left published would interrupt the owner's
     * later waits that belong to no timed block. */
    nova_sched_dl_block_pop(dl->owner_scope, dl->owner_slot, dl->saved_block);
}

/* Plan 173.0 Ф.3 (A3.5): internal decision hook — called once per retained
 * child failure by the serialized decision-loop in nova_supervised_run_impl
 * (below), BEFORE that child's SpawnCtx is freed. `idx`/`err`/`ctx` are all
 * still valid at the call (ctx alive precisely because Ф.3's R1-guard
 * withheld it from the SpawnCtx pool at death — see
 * nova_scope_retain_or_release_child above).
 *
 * THIS IS THE HOOK POINT FOR 173.2 (supervision-as-effect) — `on_child_fail`
 * dispatch replaces this body there. Plan 173.0 itself does not implement
 * any supervision policy (per §3/§EXEC: "hook-точка для 173.2 ... сам
 * эффект НЕ реализуешь"): the DEFAULT policy for 173.0 is a pure observer
 * that changes nothing — the actual escalate-all-or-throw decision (first
 * USER error re-thrown, CANCEL-only silently swallowed) remains driven
 * EXACTLY as before by q->first_error / q->first_error_atomic in this
 * function's own tail (unchanged control flow, unchanged byte-for-byte
 * externally observable behaviour — G-NEG parity gate). This function
 * existing + being called once per failure with a live ctx is the
 * infrastructure guarantee 173.0 promises; it does nothing else yet. */
static inline void nova_supervised_decide(NovaFiberQueue* scope, int idx,
                                           const NovaChildError* err, void* ctx) {
    (void)scope; (void)idx; (void)err; (void)ctx;
    /* Default policy (Plan 173.0): no-op observer. See comment above.
     * Plan 173.2: this observer remains the DEFAULT-mode hook (scope without
     * a Supervisor handler) — byte-parity guaranteed. Supervisor-mode scopes
     * take the nova_supervised_process_decisions path below instead. */
}

/* ─── Plan 173.2: supervision-as-effect — decision execution ───
 *
 * `Supervisor` is a real Nova effect (std/prelude/effects.nv):
 *     type Supervisor effect { on_child_fail(idx int, err any) -> Decision }
 *     type Decision enum Escalate | Stop
 * Strategies are handler VALUES (`with Supervisor = policy { ... }`), like
 * Time/Fail. The runtime cannot reference codegen-emitted symbols
 * (NovaVtable_Supervisor / Nova_Decision), so dispatch crosses through a
 * function pointer assigned by generated main() — the same pattern as
 * _nova_throw_scope_timeout_fn. The bridge (emit_c.rs,
 * _nova_supervisor_decide_impl):
 *   - reads the ambient `_nova_handler_Supervisor` TLS vtable (NULL →
 *     Escalate, the default);
 *   - boxes the NovaChildError into a Nova `any` (typed payload via
 *     nova_any_from_boxed, string throws/panics as `str`);
 *   - invokes the Nova handler under a local fail-frame — a handler that
 *     itself throws is treated as Escalate-with-handler-error (Q-block:
 *     `Fail` allowed, guarded against handler-fails-self recursion);
 *   - maps the returned Decision tag to the codes below. */
#define NOVA_SUPERVISE_ESCALATE       0   /* Decision.Escalate (and default) */
#define NOVA_SUPERVISE_STOP           1   /* Decision.Stop */
/* (code 2 retired: Restart family retracted from Decision — D416 amend
 * 2026-07-10; the dictionary is complete with Escalate|Stop.) */

/* Assigned by generated main() when the CU knows the Supervisor effect
 * (prelude present). NULL → every decision defaults to Escalate. Signature
 * erased to void* so runtime TUs (effects.c) can define the storage without
 * seeing NovaFiberQueue/NovaChildError. */
extern nova_int (*_nova_supervisor_decide_fn)(void* scope, nova_int idx,
                                              const void* err);

/* Serialized decision pass for supervisor-mode scopes (has_supervisor).
 * Runs ONLY on the scope's drive thread — from nova_supervised_run_impl's
 * drain loop (one call per iteration: failures are decided while siblings
 * are still running, so an Escalate can cancel them EARLY, and a Stop lets
 * them finish undisturbed) and once more after the drain completes (final
 * catch-up under the pending_remote==0 acquire gate).
 *
 * Per-slot protocol: acquire-load of `published` (pairs with the child's
 * release-store in nova_fiber_report_child_kinded) → plain fields readable;
 * `decided` is drive-thread-only. Each failure is fed to the handler EXACTLY
 * once, in slot order (deterministic within one pass).
 *
 * Decision execution:
 *   ESCALATE — feed the child's error into the scope's primary machinery
 *     (nova_fiber_report_atomic_kinded: precedence PANIC > USER > CANCEL +
 *     cancel_requested broadcast — exactly what the child itself does on
 *     the default path, so the re-throw tail needs NO changes).
 *   STOP — drop: no primary election, no cancellation; the slot stays
 *     retained (not lost silently — child_error[] keeps it).
 *   (Restart family retracted from Decision — D416 amend 2026-07-10;
 *    the bridge maps any non-Stop tag to ESCALATE defensively.)
 *
 * Induced sibling cancellations (kind CANCEL) are consumed silently: they
 * are the CONSEQUENCE of an escalation, not a root failure — the handler
 * sees only genuine child failures (USER/USER_TYPED/PANIC). */
static inline void nova_supervised_process_decisions(NovaFiberQueue* q) {
    if (!q->has_supervisor || !q->child_error || q->_deciding) return;
    q->_deciding = true;
    for (int i = 0; i < q->child_count; i++) {
        NovaChildError* ce = &q->child_error[i];
        if (ce->decided) continue;
        if (!nova_abool_load(&ce->published)) continue;
        ce->decided = true;
        if (ce->kind == NOVA_THROW_CANCEL) continue;
        nova_int code = _nova_supervisor_decide_fn
            ? _nova_supervisor_decide_fn((void*)q, (nova_int)i, (const void*)ce)
            : (nova_int)NOVA_SUPERVISE_ESCALATE;
        switch ((int)code) {
            case NOVA_SUPERVISE_STOP:
                break;
            case NOVA_SUPERVISE_ESCALATE:
            default:
                ce->escalated = true;  /* D414 §1: участвует в primary/suppressed */
                nova_fiber_report_atomic_bytes(q, ce->msg, ce->message, ce->kind,
                                                ce->reason, ce->payload, ce->tid);
                break;
        }
    }
    q->_deciding = false;
}

/* Round-robin run: resume each live fiber until all are dead.
 * After all fibers complete, if any threw — re-throw on main-flow.
 *
 * Plan 22 Ф.4: когда все живые fiber'ы parked (никто не ready), idle —
 * uv_run UV_RUN_ONCE. Это блокирует main-thread в kernel-wait'е до
 * ближайшего libuv-события (наш timer's callback пробудит fiber). Так
 * scheduler не жжёт CPU busy-loop'ом.
 *
 * Plan 47: `tok` (nullable) — cancel-токен `supervised(cancel: tok)`.
 * Отвязывается ПЕРЕД любым re-throw/interrupt — scope (`q`) живёт на
 * стеке сгенерированного C-frame'а и становится невалидным после
 * longjmp'а, поэтому `bound_scope` нельзя оставлять висеть.
 */

/* Plan 201 (владелец: «механика, не инвариант-в-комментарии»): единая
 * scope re-throw точка, ЯВНО принимающая suppressed-цепочку параметром —
 * заменяет удалённый ambient TLS-слот `_nova_pending_suppressed`. Раньше
 * механизм полагался на недоказанный руками инвариант «между постановкой
 * слота и потреблением ближайшим throw нет точки планирования»; теперь
 * цепочка физически идёт по стеку вызова (аргумент), планирование между
 * "составить цепочку" и "бросить" структурно не может её потерять/подменить
 * — компилятору/ревьюеру нечего инспектировать вручную.
 *
 * Supervised scopes and dedicated joins share dispatch by kind. The latter
 * already has a length-delimited message that need not be NUL-terminated. */
static inline void nova_rethrow_scope_message(nova_str msg, NovaThrowKind kind,
                                           void* payload, NovaTypeId tid,
                                           NovaErrorChain* suppressed,
                                           const NovaThrowSite* site,
                                           const NovaThrowTrace* trace) {
    /* №445/D462: вернуть диагностику первой ошибки в АКТИВНЫЙ бакет —
     * переброс идёт на вызывающем C-потоке, чей бакет к упавшему
     * файберу отношения не имеет. Без этого терминальный дамп
     * печатает отказ без throw-site и без `?`-трассы. */
    if (site && site->file) {
        _nova_throw_site  = *site;
        if (trace) _nova_throw_trace = *trace;
    }
    if (kind == NOVA_THROW_USER_TYPED) {
        nova_throw_typed_ex(msg, payload, tid, suppressed);
        return;  /* unreachable */
    }
    if (kind == NOVA_THROW_PANIC) {
        nv_panic_payload_ex(msg, payload, tid, suppressed);
        return;  /* unreachable */
    }
    /* D414: a child string throw reaches its matching Fail only here,
     * just like the typed path above. Cleanup landings defer dispatch. */
    nova_fail_string_ex(msg, suppressed);
}

static inline void nova_rethrow_scope_diag(const char* err_cstr, NovaThrowKind kind,
                                           void* payload, NovaTypeId tid,
                                           NovaErrorChain* suppressed,
                                           const NovaThrowSite* site,
                                           const NovaThrowTrace* trace) {
    nova_rethrow_scope_message(nova_str_from_cstr(err_cstr), kind, payload, tid,
                               suppressed, site, trace);
}

/* Re-throw a scope's primary error out of the scope WITH its kind, its
 * payload and its type id: a typed throw (Plan 83.10 -- `with Fail[int]`
 * must fire), a panic (Plan 173 Ф.6 -- not degraded to a catchable USER),
 * and a plain USER otherwise. One function for both halves of the record:
 * the local branch of the join used to carry less than the cross-worker one
 * (registry 221.1, the unhandled typed Fail printed as USER). */
static inline void nova_rethrow_first_error(const char* err_cstr, NovaThrowKind kind,
                                            void* payload, NovaTypeId tid,
                                            NovaErrorChain* suppressed,
                                            const NovaThrowSite* site,
                                            const NovaThrowTrace* trace) {
    if (kind == NOVA_THROW_USER_TYPED || kind == NOVA_THROW_PANIC) {
        nova_rethrow_scope_diag(err_cstr, kind, payload, tid, suppressed, site, trace);
    }
    nova_rethrow_scope_diag(err_cstr, NOVA_THROW_USER, NULL, NOVA_TID_NONE,
                            suppressed, site, trace);
}

static inline void nova_rethrow_scope_str(nova_str msg, NovaThrowKind kind,
                                         void* payload, NovaTypeId tid,
                                         NovaErrorChain* suppressed) {
    nova_rethrow_scope_message(msg, kind, payload, tid, suppressed, NULL, NULL);
}

/* Same-fiber переброс (supervised-guard, эмитится codegen'ом): активный
 * бакет принадлежит ЭТОМУ же файберу, throw-site и `?`-трасса в нём уже
 * верные — снимок не передаётся и ничего не перетирает. Сигнатура
 * сохранена ровно ради того, чтобы эмит codegen'а остался прежним. */
static inline void nova_rethrow_scope(const char* err_cstr, NovaThrowKind kind,
                                       void* payload, NovaTypeId tid,
                                       NovaErrorChain* suppressed) {
    nova_rethrow_scope_diag(err_cstr, kind, payload, tid, suppressed, NULL, NULL);
}

/* [221.1 #2048] One step up the driver chain. A scope is driven by the fiber
 * whose body contains it; that fiber was spawned into some scope of its own.
 * `*scope` is such a scope: the step yields the fiber that drives it (NULL at
 * the top: a scope with no owner, or a dead owner) and moves `*scope` to the
 * scope THAT fiber was spawned into, or NULL at the top. The (owner_scope,
 * owner_slot) pair is snapshotted at scope init and never changes; a scope
 * outlives its children and its driver fiber outlives the scope, so every
 * step a live fiber takes from its own chain is a live link. */
static inline mco_coro* nova_scope_chain_up(NovaFiberQueue** scope) {
    NovaFiberQueue* p = *scope;
    *scope = NULL;
    if (!p || !p->owner_scope || p->owner_slot < 0) return NULL;
    /* ACQUIRE pairs with the RELEASE store in nova_scope_alloc_slot, as in
     * nova_runtime_cancel_worker_fibers. */
    int count = (int)__atomic_load_n(&p->owner_scope->count, __ATOMIC_ACQUIRE);
    if (p->owner_slot >= count) return NULL;
    mco_coro* owner = p->owner_scope->fibers[p->owner_slot];
    if (!owner || mco_status(owner) == MCO_DEAD) return NULL;
    NovaSpawnCtxBase* octx = (NovaSpawnCtxBase*)mco_get_user_data(owner);
    NovaFiberQueue* next = octx ? octx->_nova_parent_scope : NULL;
    if (next == p) return owner;  /* no progress: the chain ends here */
    *scope = next;
    return owner;
}

/* [221.1 #2048] Nearest cancelled ancestor of the join `q` is driving, seen
 * from the fiber that drives q; NULL when no ancestor is cancelled. Level 0 is
 * the scope the driver was SPAWNED INTO (its `_nova_parent_scope`, set once at
 * spawn); each further level is nova_scope_chain_up from the previous one.
 * Caller: the driver thread, inside its own join loop. */
static inline NovaFiberQueue* nova_scope_cancelled_ancestor(NovaFiberQueue* q) {
    mco_coro* co = mco_running();
    if (!co) return NULL;
    NovaSpawnCtxBase* ctx = (NovaSpawnCtxBase*)mco_get_user_data(co);
    NovaFiberQueue* p = ctx ? ctx->_nova_parent_scope : NULL;
    for (int depth = 0; p && p != q && depth < 256; depth++) {
        if (nova_abool_load(&p->cancel_requested)) return p;
        nova_scope_chain_up(&p);
    }
    return NULL;
}

/* A join resumed inline must let its resumer make progress before waiting.
 * The resumer can be an unrelated sibling whose completion supplies a value
 * this join's child needs (found during registry No.2191). Restricting this to structural
 * descendants leaves an acyclic program blocked by the nested C call stack.
 * minicoro keeps prev_co live until this resume returns. */
static inline bool nova_fiber_has_resumer(void) {
    mco_coro* me = mco_running();
    return me && me->prev_co;
}

/* Registry 221.1 No.2155: WHERE the fibers stand when a join does not end.
 * The supervised watchdog dumps only for STUCK fibers; a join whose children
 * are all parked on I/O that nothing will complete reads as "healthy
 * idle-on-IO" and is silent until the timeout (measured: nova-tls
 * cancellation_test; the CI timeout of No.2133 has the same shape). A check
 * inside the join loop cannot fire either: the loop blocks in uv_run. So the
 * clock is a libuv timer of the loop itself. NOVA_WATCHDOG_DUMP_IDLE_SECS=N
 * (0 = off, the default): the join loop notes on every pass how many
 * children are alive; N seconds without a change in that number dump the
 * runtime state once -- every live fiber with its pending handle and the
 * return addresses on its stack. Diagnostics only: nothing is aborted and
 * nothing is changed for a program that does not set the knob. */
typedef struct NovaIdleDumpState {
    uint64_t last_progress_ns;
    int      last_alive;
    int      secs;
    int      fired;
    int      armed;
    struct NovaIdleDumpState* prev;
} NovaIdleDumpState;
/* [221.1 №TBD, class "mutable static in a header-only runtime"] defined in
 * runtime.c, extern here: `static` TLS in a header gives every multi-TU
 * part its own trio, so the idle-dump timer armed via one part's
 * _nova_idledump_touch would tick against another part's NULL state. */
extern NOVA_THREAD_LOCAL struct NovaIdleDumpState* _nova_idledump_active;
extern NOVA_THREAD_LOCAL uv_timer_t _nova_idledump_timer;
extern NOVA_THREAD_LOCAL nova_bool _nova_idledump_timer_started;
/* A borrowed stack address belongs to the executing coroutine, not the OS
 * thread. mco_running performs a migration-safe lookup. Native join drivers
 * use their own TLS chain; resuming a coroutine neither inherits nor replaces
 * that chain. This also covers raw mco_resume and nova_fiber_run callers. */
static inline NovaIdleDumpState** _nova_idledump_active_slot(void) {
    mco_coro* co = mco_running();
    return co ? &co->nova_idle_dump_active : &_nova_idledump_active;
}
static inline void _nova_idledump_check(NovaIdleDumpState* st) {
    if (!st || !st->armed || st->fired || st->secs <= 0) return;
    if ((uv_hrtime() - st->last_progress_ns) / 1000000000ULL < (uint64_t)st->secs) return;
    st->fired = 1;
    char buf[64];
    snprintf(buf, sizeof(buf), "supervised-join-idle-%ds", st->secs);
    nova_runtime_dump_state(buf);
}
static void _nova_idledump_tick(uv_timer_t* h) {
    (void)h;
    _nova_idledump_check(*_nova_idledump_active_slot());
}

/* Yield without a cancellation safepoint: the join's decision loop owns
 * cancellation delivery. The worker queues this yielded fiber for another
 * turn, allowing the resumer to finish its own independent work. */
static inline void nova_join_yield_to_resumer(NovaIdleDumpState* idle) {
    uv_run(nova_current_loop(), UV_RUN_NOWAIT);
    /* A timer tick under the resumer cannot observe this join. */
    _nova_idledump_check(idle);
    uv_sleep(1);
    mco_yield(mco_running());
}

static inline void _nova_idledump_touch(int alive) {
    NovaIdleDumpState* st = *_nova_idledump_active_slot();
    if (!st) return;
    if (alive != st->last_alive) {
        st->last_alive = alive;
        st->last_progress_ns = uv_hrtime();
    }
    if (st->secs < 0) {
        st->secs = 0;
        const char* env = nova_env_read("NOVA_WATCHDOG_DUMP_IDLE_SECS");
        if (env && env[0]) {
            int v = atoi(env);
            if (v > 0) st->secs = v;
        }
        nova_env_release(env);
    }
    /* A coroutine may already have read the option on a different worker.
     * The diagnostic handle still belongs to this thread and its own loop. */
    if (st->secs > 0 && !_nova_idledump_timer_started) {
        _nova_idledump_timer_started = 1;
        uv_timer_init(nova_current_loop(), &_nova_idledump_timer);
        uv_timer_start(&_nova_idledump_timer, _nova_idledump_tick, 1000, 1000);
    }
}
static inline void _nova_idledump_arm(NovaIdleDumpState* st) {
    NovaIdleDumpState** slot = _nova_idledump_active_slot();
    st->prev = *slot;
    st->armed = 1;
    *slot = st;
}
static inline void _nova_idledump_disarm(NovaIdleDumpState* st) {
    NovaIdleDumpState** slot = _nova_idledump_active_slot();
    st->armed = 0;
    if (*slot == st) *slot = st->prev;
}
/* Rule V8 (stop is a state): a diagnostic handle must not outlive its
 * owner. The timer above lives in this thread's TLS and on this thread's
 * loop. On a worker the TLS block dies with the thread at
 * `uv_thread_join`, while the loop is run once more by
 * `nova_runtime_shutdown` (net closes) -- the first `uv_run` walked the
 * timer heap, read the dead block and the process died with SIGSEGV on
 * its way out (15 of 15 runs, registry 221.1). The thread that owns both
 * closes the handle while it is still alive. `uv_close` alone is not
 * enough: the first version stopped here and the stop tail still died --
 * the handle stayed linked in the loop's handle queue, which is walked by
 * the same `uv_run` (gdb: `handle_queue.prev` inside the dead TLS block).
 * The queue entry is removed by the closing phase, so the loop is pumped
 * once right here, by its own thread. */
static inline void _nova_idledump_thread_exit(void) {
    if (!_nova_idledump_timer_started) return;
    uv_timer_stop(&_nova_idledump_timer);
    uv_close((uv_handle_t*)&_nova_idledump_timer, NULL);
    uv_run(nova_current_loop(), UV_RUN_NOWAIT);
    _nova_idledump_timer_started = 0;
    _nova_idledump_active = NULL;
}

/* Plan 83.11 §12.31: wait for driver to finish processing any in-flight
 * CANCEL_SCOPE jobs that hold a pointer to this scope. NovaFiberQueue is
 * stack-allocated by codegen; if we return now while the driver still has
 * a job referencing q, the next stack frame reuses the memory and the
 * driver's deref reads garbage → SEGV in `_nova_driver_handle_cancel_scope`.
 * See §12.31 for VEH-localized crash analysis. ACQUIRE load synchronizes
 * with the driver's RELEASE decrement at end of handle_cancel_scope.
 *
 * Every exit of the scope's frame goes through here, the join's tail AND
 * the early exit of a `supervised(cancel:/timeout:/deadline:)` body
 * (221.1 №TBD): binding an already-cancelled token delivers the cancel at
 * once, which submits the job before the body runs a single line, and a
 * `return` from the body leaves the function without ever reaching the
 * join. The exit lines of the block drain the counter for the same reason
 * the tail does -- the frame must outlive the job. */
static inline void nova_scope_drain_driver_jobs(NovaFiberQueue* q) {
    if (_nova_on_worker_thread() && mco_running()) {
        nova_driver_await_ack(q);
        return;
    }
    while (nova_aint_load(&q->pending_driver_jobs) > 0) {
        uv_run(nova_current_loop(), UV_RUN_NOWAIT);
        if (nova_aint_load(&q->pending_driver_jobs) > 0) {
            uv_sleep(1);  /* yield ~1ms; driver thread is independent of our loop */
        }
    }
}

static inline void nova_supervised_run_impl(NovaFiberQueue* q,
                                            NovaCancelToken* tok) {
    /* Plan 83.11 Phase A diagnostics (Variant B, 2026-05-27): watchdog timer.
     * If supervised wait exceeds NOVA_WATCHDOG_DUMP_SECS (default 5s on main
     * thread, disabled on worker threads to avoid re-entrance noise), dump
     * runtime state once. Env-controlled: NOVA_WATCHDOG_DUMP_SECS=N (0=off). */
    uint64_t _watchdog_start = uv_hrtime();
    bool     _watchdog_fired = false;
    NovaIdleDumpState _watchdog_idle_state = {0, -1, -1, 0, 0, NULL};  /* Registry 221.1 No.2155 */
    _nova_idledump_arm(&_watchdog_idle_state);
    int      _watchdog_threshold_secs = 5;
    {
        const char* env = nova_env_read("NOVA_WATCHDOG_DUMP_SECS");
        if (env && env[0]) {
            int v = atoi(env);
            if (v >= 0) _watchdog_threshold_secs = v;
        }
        nova_env_release(env);
    }
    bool _watchdog_enabled = !_nova_on_worker_thread()
                              && _watchdog_threshold_secs > 0;
    if (_watchdog_enabled) {
        nova_runtime_set_watchdog_scope((struct NovaFiberQueue*)q);
    }
    /* Plan 174 (D349): scope deadline — absolute monotonic ns (0 = none),
     * inherited+tightened by nova_scope_init/codegen. On expiry we deliver
     * cooperative cancel to this scope (waking parked fibers early) and latch
     * `_dl_fired` so the tail throws a typed TimeoutError. */
    int64_t _dl_ns    = q->deadline_ns;
    bool    _dl_fired = false;
    /* Plan 173.0 Ф.2 R2 tripwire: latch BEFORE the drain loop starts — every
     * remote child was spawned into `q` on this thread earlier in program
     * order (see NovaChildError comment). nova_scope_grow_children asserts
     * this stays false for its whole call, proving no grow-during-drain. */
    q->_drain_started = true;
    for (;;) {
        int alive = nova_supervised_step(q);
        _nova_idledump_touch(alive);  /* Registry 221.1 No.2155: every pass of the join */
        /* Plan 173.2: supervisor-mode scopes decide retained failures WHILE
         * siblings still run — serialized, on this (drive) thread. A failing
         * child's epilogue calls nova_runtime_signal_main(), so the uv_run
         * waits below wake promptly and the decision latency is one loop
         * iteration. No-op (single flag test) for default scopes. */
        if (q->has_supervisor) nova_supervised_process_decisions(q);
        /* Plan 174 (D349): deadline gate. Fire once, and only if the scope
         * wasn't already cancelled by a bound token (earliest-of-the-two wins
         * — token cancel takes precedence, no bogus TimeoutError). */
        if (_dl_ns != 0 && !_dl_fired
            && !nova_abool_load(&q->cancel_requested)
            && time_monotonic_ns() >= _dl_ns) {
            _dl_fired = true;
            nova_scope_cancel_request(q, NULL, NOVA_CANCEL_CAUSE_DEADLINE);
        }
        /* [item 19 root 3] ancestor-cancel propagation gate. The join loop
         * exits only when every child is done; cancellation reaches it by
         * releasing the children (deliver_cancel on q). But a fiber driving
         * a NESTED supervised scope observes cancellation only on q itself
         * (deadline gate above, bound token) — never on the scope it was
         * SPAWNED INTO. At pre-exit the orphan-drain stop sets cancel on the
         * orphan scope; a detached fiber whose parent_scope IS the orphan
         * sits in THIS loop driving its nested q (cancel_req=0), pumping
         * (worker_pump_scope / deadline_run_once) without ever passing a
         * nova_fiber_yield safepoint — so the parent's flag is never seen,
         * q is never cancelled, q's parked pipe children never get their
         * stop_cb (the cancel_worker_fibers walk matches parent_scope==q,
         * and nobody calls it for q), and the orphan's pending_remote never
         * reaches 0 (measured: item19_nested_scopes_exit RED dump — orphan
         * cancel_req=1 remote=8, eight join-loop drivers RUNNING/READY
         * parked=0, nested scopes cancel_req=0, pipe fibers parked with a
         * live _pp_stop_cb; the Canopus hub hang of 2026-11-19 is the same
         * shape). Propagate: when the driving fiber's own parent scope is
         * cancelled and q is not, deliver the SAME cancel to q — the
         * existing fan-out then releases q's parked children, they unwind
         * CANCEL, remote reaches 0, the loop exits. Cascades through deeper
         * nesting level by level (each driver's parent is the scope above).
         * Healthy scopes: no ancestor is cancelled, this is one atomic load
         * per iteration; token/deadline paths are unchanged. Same parent-scope
         * fallback identity as nova_fiber_yield's cancel check (ctx set once
         * at spawn, never repointed).
         *
         * ONE request (rule V5). A one-shot request raced children that
         * parked AFTER its walk ran: they missed the wake, and with q
         * already flagged a fire-once gate never reached them again
         * (measured then: 8/12 clean exits). The loop used to repeat the
         * request every 20 ms until q drained. The repeat is gone: a wait
         * reads the flag of its scope at its own entry (the primitives
         * are migrated), so a child that enters its wait after the walk
         * interrupts itself, and the walk is only the delivery to what
         * already sleeps. Carrier: cancel_after_walk_interrupts_waits --
         * Condvar.wait, Mutex.lock and a receive entered 0, 1 and 2 yields
         * around the cancel, 150 rounds; 10 of 10 with the repeat, 10 of 10
         * without. */
        {
            /* [221.1 #2048] ANY cancelled ancestor, not only the direct parent.
             * The gate above assumed the parent's own driver keeps looping and
             * flags its scope. It does not: a join resumes a ready child inline
             * (nova_supervised_step -> nova_resume_fiber), so while that child
             * drives its own nested join the parent's loop is suspended inside
             * the resume and its gate runs only after the child returns. With
             * one worker that is the only running loop (measured: orphan
             * cancel=1, the outer scope cancel=0, the worker parked in
             * nova_runtime_worker_pump_scope of the inner scope, its child
             * armed in NOVA_SLEEP_DRV_ARMED until 120s). The flag has to travel
             * down the driver chain from here instead: scope -> owner
             * (scope, slot) -> that fiber's spawn parent -> ... Each link is
             * live by construction -- a scope outlives its children and its
             * driver fiber outlives the scope. */
            NovaFiberQueue* _r3_parent = nova_scope_cancelled_ancestor(q);
            if (_r3_parent) {
                if (!nova_abool_load(&q->cancel_requested)) {
                    nova_scope_cancel_request(q, _r3_parent->cancel_reason_ptr,
                                              NOVA_CANCEL_CAUSE_ANCESTOR);
                }
            }
        }
        if (alive == 0) {
            /* Plan 44.5 Layer 5: local done — но могут быть remote
             * fiber'ы running на workers. Wait для них. */
            int remote = (int)nova_aint_load(&q->pending_remote);
            if (remote == 0) break;
            /* Plan 83.11 Phase A + Plan 187 [M-187-watchdog-idle-server-kill]:
             * watchdog check. A supervised scope waiting on `pending_remote`
             * with local `count == 0` (this branch) is NOT by itself a hang
             * signature — it's exactly the shape of a healthy long-lived
             * server's accept-loop fiber, legitimately parked in `uv_accept`
             * (or any other suspending I/O op) on a worker thread, forever
             * (until a connection arrives). Only fire the (alarming, full
             * runtime-state) dump when `nova_runtime_has_stuck_fibers()`
             * confirms an actual lost-wake/orphaned slot (SUSPENDED but NOT
             * parked) — the same signature the dump's own per-slot detail
             * already flags as "STUCK_ALIVE_NOT_PARKED". If everything is
             * legitimately parked, re-arm (reset the elapsed-time clock)
             * instead of firing once-and-silent-forever — a scope that's
             * healthy now but turns genuinely stuck later still gets
             * diagnosed, just delayed by at most one more threshold window. */
            if (_watchdog_enabled && !_watchdog_fired) {
                uint64_t now = uv_hrtime();
                uint64_t elapsed_ns = now - _watchdog_start;
                if (elapsed_ns / 1000000000ULL >= (uint64_t)_watchdog_threshold_secs) {
                    /* №656: has_stuck_fibers СЛЕП к никогда не стартовавшему
                     * ребёнку — он ищет SUSPENDED-not-parked по слотам, а у
                     * неисполненного нет ни корутины, ни слота. Доказано
                     * живым зависанием 2026-08-14: remote=1, все очереди
                     * пусты, дамп не сработал (лог из одной строки). */
                    if (nova_runtime_has_stuck_fibers()) {
                        _watchdog_fired = true;
                        char buf[64];
                        snprintf(buf, sizeof(buf),
                                 "supervised-watchdog-%ds-remote-%d",
                                 _watchdog_threshold_secs, remote);
                        nova_runtime_dump_state(buf);
                    } else {
                        _watchdog_start = now;  /* healthy idle-on-IO — re-arm */
                    }
                }
            }
            /* Plan 83.10.3 (2026-05-26): nested supervised on worker thread.
             * When supervised_run_impl runs on a worker (fiber body calls
             * supervised{spawn{...}}), the worker is blocked here and cannot
             * return to its _worker_main pickup loop to drain its own
             * runnext/deque. Fibers pushed into this worker's deque for scope
             * q will never run → hang (pending_remote stays > 0 forever).
             * Fix: cooperatively drain the worker's own deque/runnext for
             * fibers belonging to q. For fibers on other workers,
             * pump_scope polls with UV_RUN_NOWAIT + uv_sleep(1) (1ms); no
             * broadcast needed — outer loop re-checks pending_remote. */
            /* Let the inline resumer progress before waiting on children. */
            if (nova_fiber_has_resumer() || nova_owner_in_step()) {
                nova_join_yield_to_resumer(&_watchdog_idle_state);
                continue;
            }
            if (_nova_on_worker_thread()) {
                nova_runtime_worker_pump_scope((struct NovaFiberQueue*)q);
            } else {
                _nova_scope_deadline_run_once(_dl_ns);  /* Plan 174 (D349) */
            }
            continue;
        }
        /* alive > 0: либо есть ready fiber'ы, либо ВСЕ alive = parked.
         * Если ready=0 и parked>0 → idle в uv_run UV_RUN_ONCE. */
        int parked = nova_sched_count_parked(q);
        if (parked > 0 && parked == alive) {
            /* The local-parked wait must also let an inline resumer progress. */
            if (nova_fiber_has_resumer() || nova_owner_in_step()) {
                nova_join_yield_to_resumer(&_watchdog_idle_state);
                continue;
            }
            _nova_scope_deadline_run_once(_dl_ns);  /* Plan 174 (D349) */
        }
    }
    _nova_idledump_disarm(&_watchdog_idle_state);  /* Registry 221.1 No.2155 */
    /* Registry 221.1, the cancel racing the scope's exit: unbind the
     * token HERE, before the frame is taken apart, not at the tail. The
     * join loop is over: nothing below needs the binding, and everything
     * below takes the scope to pieces -- the driver jobs are drained, the
     * scheduler state is dropped, the latch is released. A cancel that
     * finds the token bound delivers into all of that: under the token's
     * lock the scope was whole as long as the frame lived, but a delivery
     * between the drain of the driver jobs and the unbind submitted a job
     * for a frame that was about to return, and read `sched_state` while
     * nova_sched_drop_state cleared it (ThreadSanitizer on the door
     * fixture: nova_sched_find_state against nova_sched_drop_state).
     * Unbound first, the canceller finds nothing to deliver to; one that
     * is delivering holds the lock, and this call waits for it. The
     * repeat at the tail is then a no-op that keeps every longjmp exit
     * behind an unbound token. */
    if (tok) nova_cancel_token_unbind(tok);
    /* Plan 83.11 Phase A: clear watchdog scope before cleanup. */
    if (_watchdog_enabled) {
        nova_runtime_set_watchdog_scope(NULL);
    }
    /* Plan 83.11 §12.31: the scope's frame outlives its driver jobs. */
    nova_scope_drain_driver_jobs(q);
    /* [196.6 / D466 §6 class]: same guarantee for the WORKER-side post-mortem
     * sweep of remote children (mco_destroy → retain_or_release_child →
     * pool_release). A child's epilogue decrements pending_remote INSIDE the
     * fiber; the sweep runs after the fiber returns and dereferences THIS
     * stack-allocated scope (child_capacity/child_error/child_ctx). Returning
     * before every sweep finished lets the next stack frame reuse the memory
     * → the sweep reads garbage / writes child_ctx into a live frame (Plan
     * 198 floating AV). Wait here — strictly BEFORE the decision-loop below
     * reads child_ctx[] (a retained store must be visible: release-dec in the
     * sweep pairs with this acquire load). Typical wait: zero iterations —
     * the sweep is the very next thing the worker does after the fiber
     * returns. See pending_sweeps field doc. */
    {
        while (nova_aint_load(&q->pending_sweeps) > 0) {
            uv_run(nova_current_loop(), UV_RUN_NOWAIT);
            if (nova_aint_load(&q->pending_sweeps) > 0) {
                uv_sleep(1);
            }
        }
    }
    /* Cleanup sched-state for этого scope'а (если был alloc'ом). */
    nova_sched_drop_state(q);
    /* [221.1 #2050] the body is over — its direct waits can no longer
     * register. Covers the scopes that carry no cancel token (deadline
     * gate, ancestor re-delivery); for a token scope this repeats the
     * release nova_cancel_token_unbind does below, as a no-op. */
    nova_scope_release_pre_cancel(q);
    /* Plan 173.0 Ф.3 (A3.4): serialized failure-decision loop. Runs exactly
     * here — pending_remote==0 already observed (loop above only exits with
     * remote==0), so every remote child that will ever report is done
     * reporting; nova_sched_drop_state just ran, so this is STRICTLY BEFORE
     * ctx_pins is freed below (§EXEC ordering: retention(step-death) →
     * loop/hook(here) → free ctx(ctx_pins block) → re-throw(tail)).
     * Iterates every retained failure ONCE, ctx alive at the call (Ф.3
     * R1-guard withheld it from the pool at death) — then releases each
     * retained ctx back to its pool now that the decision hook has run. */
    if (q->child_error) {
        if (q->has_supervisor) {
            /* Plan 173.2: final catch-up decision pass — pending_remote==0
             * was observed above (the loop only exits with remote==0), so
             * every report is visible; any failure whose publish landed
             * after the last in-loop pass is decided here, still strictly
             * before the retained ctx is released below. */
            nova_supervised_process_decisions(q);
        } else {
            for (int _nv_di = 0; _nv_di < q->child_count; _nv_di++) {
                if (q->child_error[_nv_di].msg != NULL) {
                    void* _nv_dctx = q->child_ctx ? q->child_ctx[_nv_di] : NULL;
                    nova_supervised_decide(q, _nv_di, &q->child_error[_nv_di], _nv_dctx);
                }
            }
        }
        for (int _nv_di = 0; _nv_di < q->child_count; _nv_di++) {
            if (q->child_ctx && q->child_ctx[_nv_di]) {
                NovaSpawnCtxBase* _nv_rctx = (NovaSpawnCtxBase*)q->child_ctx[_nv_di];
                nova_spawn_pool_release(_nv_rctx, _nv_rctx->_nova_pool_size);
                q->child_ctx[_nv_di] = NULL;
            }
        }
    }
    /* Plan 44.5 Layer 5: prefer cross-worker first_error_atomic (set
     * через CAS из worker fiber'а) над single-thread first_error.
     * После pending_remote == 0 cause-effect через atomic release/acquire
     * — main видит final значение atomic. */
    const char* atomic_err = (const char*)nova_aptr_load(&q->first_error_atomic);
    const char* err = q->first_error ? q->first_error : atomic_err;
    nova_bool pending = q->interrupt_pending;
    nova_bool via_ptr = q->interrupt_via_ptr;
    nova_int  ivalue  = q->interrupt_value;
    void*     iptr    = q->interrupt_value_ptr;
    q->count = 0;
    /* Plan 47: unbind токен ПЕРЕД любым longjmp'ом (re-throw / interrupt).
     * После unbind'а `tok->bound_scope == NULL` → последующий `tok.cancel()`
     * / повторный bind безопасны; `tok` (caller-owned, GC) переживает
     * unwind. На normal-пути (нет err/pending) unbind тоже здесь.
     * Since the fix of the cancel racing the scope's exit it already ran
     * at the start of the teardown (see there); this is the idempotent
     * repeat. */
    if (tok) nova_cancel_token_unbind(tok);
    /* Plan 83.11 §11.6 V2 [M-83.11-ctx-pins-scope-cleanup] (2026-06-08):
     * free uncollectable ctx_pins[] array on scope exit. Без этого array
     * (~128B-8KB tail) leaks per supervised scope until process exit.
     * Token остаётся reachable через caller's stack ref (Boehm scans stack
     * roots) даже после free — array нужен был только для cross-worker
     * pointer-chain reachability (Plan 83.11 §11.6), который заканчивается
     * на scope exit. SpawnCtx entries also already cleaned up via their
     * own nova_spawn_pool_release lifecycle. Runs before ALL exit paths
     * (re-throw at line ~1958, interrupt at ~1911, CANCEL return at ~1937,
     * normal fall-through). */
    if (q->ctx_pins) {
        nova_free_uncollectable(q->ctx_pins);
        q->ctx_pins       = NULL;
        q->ctx_pins_count = 0;
        q->ctx_pins_cap   = 0;
    }
    /* Plan 174 (D349): restore the enclosing active scope on EVERY exit path
     * (normal + interrupt + CANCEL-return + re-throw + TimeoutError longjmp).
     * Codegen's post-run `_nova_active_scope = prev` covers only the normal
     * fall-through; the longjmp paths below skip it, which would leave the TLS
     * dangling at this (freed) stack scope and corrupt the next scope's
     * inherited deadline. Idempotent with the codegen restore on the normal
     * path (same value). */
    _nova_active_scope = q->saved_active_scope;
    /* Pending interrupt from a fiber's handler-method takes priority over
     * fiber-throw error: handler ran successfully, decided to interrupt
     * the with-block. Re-issue on main-flow where the with-frame is reachable.
     * Plan 39 Issue A: dispatch на ptr-variant если interrupt был pointer. */
    if (pending) {
        if (via_ptr) {
            nova_interrupt_ptr(iptr);
        } else {
            nova_interrupt(ivalue);
        }
        /* unreachable */
    }
    /* Plan 49 Ф.3 + Ф.5: kind-aware re-throw.
     * CANCEL → scope отменён штатно, наружу НИЧЕГО не летит (отмена сделала
     *          работу). Это паритет с Go: `ctx` отменён → функция просто
     *          возвращается.
     * USER  → реальная ошибка fiber'а. Re-throw на main flow; внешний
     *          `with Fail` handler пользователя поймает её.
     * USER-precedence (Ф.2) гарантирует что если БЫЛИ и CANCEL и USER —
     * naружу всплывёт USER (реальная ошибка не теряется).
     *
     * Plan 49 Ф.5: kind для cross-worker (M:N) ошибок читается из
     * first_error_atomic_kind. Приоритет: local first_error побеждает над
     * atomic (если оба есть — local зафиксировался первым в этом thread'е).
     * Если только atomic — берём atomic_kind. */
    /* Plan 174 (D349): the scope deadline fired. Surface it as a typed
     * `TimeoutError` — UNLESS a real USER error propagated, in which case
     * USER-precedence applies (the genuine error wins; the deadline merely
     * cancelled the siblings). CANCEL-only or error-free scope → TimeoutError.
     * Runs after tok-unbind + ctx_pins free above, so the longjmp leaves no
     * dangling scope state (same discipline as the USER re-throw below). */
    /* The cross-worker report, read as one snapshot (see
     * nova_scope_first_error_snapshot). Its pointer is the error when the
     * scope has no local one. */
    NovaThrowKind _nv_afe_kind = NOVA_THROW_USER;
    void* _nv_afe_payload = NULL;
    NovaTypeId _nv_afe_tid = NOVA_TID_NONE;
    NovaFiberErrorMeta err_message = q->first_error_message;
    const char* _nv_afe = q->first_error ? NULL
        : nova_scope_first_error_snapshot_message(q, &_nv_afe_kind, &_nv_afe_payload,
                                                &_nv_afe_tid, &err_message);
    if (_nv_afe) err = _nv_afe;
    if (_dl_fired) {
        NovaThrowKind _dk = q->first_error ? q->first_error_kind
                                           : _nv_afe_kind;
        if (!err || _dk == NOVA_THROW_CANCEL) {
            nova_throw_scope_timeout(_dl_ns);
            /* unreachable */
        }
    }
    if (err) {
        nova_str primary_message = nova_fiber_error_message(err, err_message);
        NovaThrowKind kind = q->first_error ? q->first_error_kind
                                            : _nv_afe_kind;
        if (kind == NOVA_THROW_CANCEL) {
            /* Отмена не убегает наружу. Caller продолжает выполнение. */
            return;
        }
        /* ── Plan 173 хвост (D414 §1 ← Ф.4), рефактор Plan 201 ──
         * Спека обещает: «Не-primary ошибки уходят в suppressed-карман».
         * Здесь (единственная точка, где primary покидает scope) собираем
         * ВСЕ прочие retained детские падения в локальную цепочку
         * `_nv_suppressed` и передаём её ЯВНЫМ параметром в
         * `nova_rethrow_scope` ниже — никакого ambient TLS-relay (был
         * `_nova_pending_suppressed`, удалён вместе с held-by-comment
         * инвариантом «нет точки планирования между постановкой и
         * потреблением»; цепочка теперь физически в аргументе вызова,
         * планированию тут нечего портить).
         * Исключаются: CANCEL-производные (следствие эскалации, не корень);
         * Stop-решённые супервизором (хендлер осознанно выкинул — D416;
         * retained в child_error[] для observability, наружу не текут);
         * сам primary. Идентификация primary: msg-указатель НЕДОСТАТОЧЕН —
         * typed-броски делят один литерал msg_repr («<nova_int>» и т.п.),
         * поэтому для atomic-primary дополнительно сверяем payload/tid/kind
         * (боксы per-throw — уникальны). Для str-бросков payload=NULL у
         * всех — совпадение всех полей = неотличимый дубликат, его всё
         * равно схлопнул бы identity-check nv_compose_suppressed (D193).
         * Порядок: prepend-compose (LIFO) + back-to-front чтение accessor'а
         * (`suppressed()` материализует цепочку с хвоста) → обход слотов по
         * ВОЗРАСТАНИЮ даёт видимый порядок = порядок слотов (spawn-порядок,
         * детерминированно). */
        NovaErrorChain* _nv_suppressed = NULL;
        {
            NovaFailFrame _nv_aggf;
            /* 173.4 Ф.2(а): сеем агрегатор СОБСТВЕННОЙ цепочкой первичной
             * ошибки. Порядок выходит верным сам собой: цепочка — LIFO-prepend,
             * а cleanup-ошибки самой первичной СТАРШЕ собранного ниже
             * scope-уровневого агрегата, то есть их место — хвост. */
            _nv_aggf.error_suppressed = q->first_error_suppressed;
            if (q->child_error) {
                nova_bool _nv_prim_local = (q->first_error != NULL);
                for (int _nv_ai = 0; _nv_ai < q->child_count; _nv_ai++) {
                    NovaChildError* _nv_ce = &q->child_error[_nv_ai];
                    if (_nv_ce->msg == NULL) continue;
                    if (_nv_ce->kind == NOVA_THROW_CANCEL) continue;
                    if (q->has_supervisor && !_nv_ce->escalated) continue;
                    nova_str secondary_message = nova_child_error_message(_nv_ce);
                    uintptr_t secondary_identity = nova_fiber_error_identity(_nv_ce->msg, _nv_ce->message);
                    if (nova_error_message_same(secondary_message, secondary_identity,
                                                primary_message, nova_fiber_error_identity(err, err_message))
                        && (_nv_prim_local
                            || (_nv_ce->payload == _nv_afe_payload
                                && _nv_ce->tid  == _nv_afe_tid
                                && _nv_ce->kind == _nv_afe_kind))) {
                        continue;  /* primary сам */
                    }
                    nv_compose_suppressed_identified(&_nv_aggf,
                                          secondary_message, secondary_identity,
                                          _nv_ce->kind,
                                          _nv_ce->payload,
                                          _nv_ce->tid);
                }
            }
            _nv_suppressed = _nv_aggf.error_suppressed;
        }
        /* The primary error leaves the scope with its kind, payload and type
         * id intact -- from whichever half recorded it, the scope's own
         * (first_error_*) or a worker's (first_error_atomic_*), picked here
         * once. Registry 221.1, "an unhandled
         * typed Fail prints the USER landing": this tail used to keep the
         * kind only on the cross-worker half (Plan 83.10) and to re-throw
         * the local one as a plain USER throw, so a typed Fail recorded by
         * the scope itself lost payload and type on its way out and the
         * typed landing of effects.h was never reached. Plan 173 Ф.6
         * (D13/D414): a child's PANIC is not degraded to a catchable USER
         * either. */
        nova_rethrow_scope_message(primary_message,
                                 q->first_error ? q->first_error_kind : _nv_afe_kind,
                                 q->first_error ? q->first_error_payload : _nv_afe_payload,
                                 q->first_error ? q->first_error_tid : _nv_afe_tid,
                                 _nv_suppressed,
                                 &q->first_error_site, &q->first_error_trace);
    }
}

/* `supervised { body }` — без cancel-токена. */
static inline void nova_supervised_run(NovaFiberQueue* q) {
    nova_supervised_run_impl(q, NULL);
}

/* `supervised(cancel: tok) { body }` — с cancel-токеном (Plan 47).
 * Токен отвязывается внутри _impl перед нормальным возвратом И перед
 * любым re-throw. */
static inline void nova_supervised_run_cancel(NovaFiberQueue* q,
                                              NovaCancelToken* tok) {
    nova_supervised_run_impl(q, tok);
}

/* nova_fiber_yield — suspend the current fiber, yielding to the scheduler.
 * Outside any fiber — no-op.
 *
 * Checks scope cancellation: if another fiber in the same scope threw,
 * `cancel_requested` is set on the scope, and this fiber throws
 * "scope cancelled" instead of yielding. The throw is caught by the
 * fiber's local fail-frame (set up by spawn-entry) — fiber dies cleanly.
 */
static inline void nova_fiber_yield(void) {
    mco_coro* co = mco_running();
    if (!co) {
        /* Plan 83.4.3 (2026-05-23) — B4 fix: yield на main thread.
         * Раньше — silent no-op. Теперь — один turn libuv loop'а
         * (UV_RUN_NOWAIT) даёт прогресс pending I/O / async-events /
         * scheduler-wake'ам. Это паритет с Node `setImmediate(cb)` /
         * Go `runtime.Gosched()` semantics on the main goroutine.
         * Безопасно: uv_run libuv поддерживает re-entrancy (drain-цикл
         * supervised_run сам может вызвать yield → не блокируется). */
        uv_loop_t* loop = nova_evloop();
        if (loop) uv_run(loop, UV_RUN_NOWAIT);
        return;
    }
    /* Cooperative cancellation check. _nova_active_scope set by step.
     * Plan 49 Ф.2: бросаем kind=CANCEL (вместо USER) и тащим причину
     * из bound token'а scope'а (если есть). Это позволяет supervised_run
     * (Ф.3) различать отмену от реальной ошибки и не пробрасывать наружу.
     *
     * [M-cancel-loop-accept-swallowed-residual] fix (221.1 Ф.2 #15,
     * 2026-07-23): under armed M:N, the WORKER's own resume preamble
     * repoints the TLS `_nova_active_scope` to the worker's bookkeeping
     * scope (`&w->scope`, see `nova_runtime_cancel_worker_fibers`'s doc
     * comment) for the ENTIRE life of a worker-run fiber — that scope is
     * never the one a user-level `supervised(timeout:/deadline:)` block
     * cancels (`nova_scope_deliver_cancel` sets `cancel_requested` on the
     * SUPERVISED scope, a genuinely different `NovaFiberQueue`). A fiber
     * that never parks — e.g. a `while` retry-loop whose every op returns
     * an immediate `Err` post-cancel, never actually blocking again (net.c
     * `accept`/`read`/`write` all short-circuit once `stage>=CLOSING`) —
     * has no registered stop_cb for `nova_runtime_cancel_worker_fibers` to
     * dispatch either, so it never observed its OWN logical scope's
     * cancellation here: confirmed by instrumentation — `nova_preempt_check`
     * WAS firing `nova_fiber_yield` every ~10ms slice (sysmon works fine),
     * but this check here never saw `cancel_requested` true because it was
     * reading the wrong scope, so the loop spun until the outer test
     * timeout, not the 300ms `supervised(timeout:)` deadline. Only
     * genuinely-parked ops (net.c reads/writes/accepts, `Time.sleep`) were
     * ever cancelled correctly — through the SEPARATE stop_cb fan-out in
     * `nova_scope_deliver_cancel`/`nova_runtime_cancel_worker_fibers`, which
     * never touches `_nova_active_scope` at all.
     *
     * Fix: fall back to the fiber's OWN ctx (`NovaSpawnCtxBase.
     * _nova_parent_scope`, set exactly ONCE at spawn time to the REAL
     * user-level scope the fiber was spawned into — see `emit_spawn`/
     * `emit_detach` codegen — and never repointed afterward, unlike
     * `_nova_active_scope`) when `_nova_active_scope` itself isn't flagged.
     * `_nova_active_scope` is checked FIRST and unchanged for every case it
     * already covered correctly (sequential/main-thread execution, where it
     * directly IS the logical scope; a fiber's OWN nested `supervised{}`
     * block, which codegen retargets `_nova_active_scope` to for its
     * duration) — this only ADDS coverage for the armed-M:N gap above.
     *
     * Plan 110.2.1.a (D188 R3): if a ConsumeScope shield is active
     * (cancel_mask_count > 0), defer the cancel-throw — the fiber is
     * currently running cleanup code that must complete (subject to
     * the exit_timeout enforced separately by suspend-entry checks).
     * Yield cooperatively без throw — cancel remains latched on scope. */
    NovaFiberQueue* _nv_cancel_scope = _nova_active_scope;
    bool _nv_cancel_hit = _nv_cancel_scope && nova_abool_load(&_nv_cancel_scope->cancel_requested);
    if (!_nv_cancel_hit) {
        NovaSpawnCtxBase* _nv_yield_base = (NovaSpawnCtxBase*)mco_get_user_data(co);
        if (_nv_yield_base && _nv_yield_base->_nova_parent_scope
            && _nv_yield_base->_nova_parent_scope != _nv_cancel_scope
            && nova_abool_load(&_nv_yield_base->_nova_parent_scope->cancel_requested)) {
            _nv_cancel_scope = _nv_yield_base->_nova_parent_scope;
            _nv_cancel_hit = true;
        }
    }
    if (_nv_cancel_hit) {
        if (nova_cancel_mask_load(co) == 0) {
            void* reason = _nv_cancel_scope->cancel_reason_ptr;
            nova_throw_cancel_reason(
                nova_str_from_cstr("scope cancelled"),
                reason);
        }
        /* shielded: cancel deferred; fall through to mco_yield. */
    }
    /* Plan 110.2.2.a (D188 R3 + D192): deadline check at cooperative
     * suspend entry. When shield active and deadline exceeded, throws
     * cleanup-timeout marker — outer ConsumeScope fail-frame catches. */
    nv_shield_check_deadline();
    mco_yield(co);
}

/* [item 19 root 3] Cancel observation for bare-park sync ops (Mutex/Condvar/
 * ReentrantMutex lock+wait). These park via nova_sched_park_with_unlock with NO
 * stop_cb, so the cancel fan-out reaches them only as a bare nova_sched_wake;
 * on resume they MUST observe the scope cancel and throw CANCEL instead of
 * re-parking forever (a nvchan.recv predicate loop would otherwise re-wait on
 * an empty buffer and keep the orphan scope's pending_remote > 0 at pre-exit).
 * Same scope identity as nova_fiber_yield: _nova_active_scope first, then the
 * fiber's spawn-time parent (a worker fiber's active scope is the worker's
 * bookkeeping scope, never the cancelled user scope). A ConsumeScope shield
 * defers the throw (cleanup must complete), matching nova_fiber_yield.
 * Returns the cancelled scope, or NULL when not cancelled / shielded. */
static inline NovaFiberQueue* nova_sync_cancel_scope(void) {
    mco_coro* co = mco_running();
    if (!co) return NULL;
    NovaFiberQueue* s = _nova_active_scope;
    bool hit = s && nova_abool_load(&s->cancel_requested);
    if (!hit) {
        NovaSpawnCtxBase* base = (NovaSpawnCtxBase*)mco_get_user_data(co);
        if (base && base->_nova_parent_scope && base->_nova_parent_scope != s
            && nova_abool_load(&base->_nova_parent_scope->cancel_requested)) {
            s = base->_nova_parent_scope;
            hit = true;
        }
    }
    if (!hit || nova_cancel_mask_load(co) != 0) return NULL;
    return s;
}

/* Throw CANCEL with the scope's bound reason (mirrors nova_fiber_yield). */
static inline void nova_sync_throw_cancel(NovaFiberQueue* s) {
    nova_throw_cancel_reason(nova_str_from_cstr("scope cancelled"),
                             s->cancel_reason_ptr);
}

/* Plan 175 (owner TODO closure, 2026-07-10): `vclock.park_until(deadline_ms)`
 * — extern "nova" hook backing `std/testing/handlers.nv` `mut_clock`'s
 * auto-idle-advance (see the big NovaVClockEntry comment block near
 * `nova_scope_init` above for the full design/rationale).
 *
 * Sequential (no fiber, e.g. a plain top-level test body) — no concurrent
 * siblings possible to coordinate with, resolves IMMEDIATELY: byte-for-byte
 * the pre-existing synchronous mock behaviour for the overwhelmingly common
 * single-flow case (D92: `_nova_active_scope` is always non-NULL in user
 * code, but `mco_running()` is NULL outside a fiber — that's the gate).
 *
 * Inside a fiber: registers this fiber's absolute virtual deadline in the
 * active scope's registry, then cooperatively yields (plain
 * `nova_fiber_yield()`, NOT `nova_sched_park` — see design comment) until
 * either (a) it observes its own entry fired, or (b) — on every resume —
 * it notices every currently-alive fiber of the scope is ALSO registered
 * here (idle) and fires the globally-earliest entry itself (which may be
 * a sibling's, not its own). Returns once its OWN entry fires. */
static inline nova_unit nova_vclock_park_until(nova_int deadline_ms) {
    if (!mco_running() || !_nova_active_scope) {
        return NOVA_UNIT;
    }
    NovaFiberQueue* scope = _nova_active_scope;
    mco_coro* self = mco_running();
    int idx = nova_vclock_register(scope, self, (int64_t)deadline_ms);
    for (;;) {
        if (nova_vclock_check_and_consume(scope, idx)) {
            return NOVA_UNIT;
        }
        /* Idle detection: every currently-alive fiber of this scope is
         * registered here (nobody has real work left) → advance to the
         * earliest pending deadline (may wake a sibling, not us).
         * `nova_vclock_alive_count` (NOT bare `nova_sched_count_alive`) —
         * see its comment for why: default ARMED M:N spawns are invisible
         * to `nova_sched_count_alive` alone. */
        if (nova_vclock_pending_count(scope) >= nova_vclock_alive_count(scope)) {
            nova_vclock_fire_earliest(scope);
        }
        nova_fiber_yield();
    }
}

/* Plan 44.7: preemption safepoint. Codegen emits a call to this at every
 * function prologue and every loop backedge. Cost on the hot (not-preempt)
 * path: one TLS load + a predicted-not-taken branch, and — only if the ptr
 * is non-NULL — one more load (~1-2 cycles total). When the sysmon thread
 * has flagged this worker as overrunning its timeslice, *_nova_preempt_ptr
 * is 1 → clear it and cooperatively yield so peer fibers get CPU.
 *
 * Safe outside a fiber (main thread, single-thread mode): _nova_preempt_ptr
 * is NULL there → pure no-op. `nova_fiber_yield()` itself also no-ops if
 * `mco_running()` is NULL — double safety.
 *
 * [M-211-preempt-flag-plain-race] (2026-07-17): the pointee (sysmon's
 * producer thread vs this consumer thread) is TSan-confirmed racy as a
 * plain access — see NovaWorker.preempt_flag field comment in runtime.c.
 * `__atomic_*(RELAXED)` here compiles to the exact same load/store
 * instruction as the old plain deref on x86/ARM (relaxed needs no fence) —
 * this is a correctness/TSan-cleanliness fix only, NOT a hot-path cost
 * change. */
static inline void nova_preempt_check(void) {
    if (NOVA_UNLIKELY(_nova_preempt_ptr != NULL) &&
        __atomic_load_n(_nova_preempt_ptr, __ATOMIC_RELAXED)) {
        /* A running fiber in WAIT is inside its park commit (nova_gopark:
         * the WAIT is published, the completion is being re-checked, and the
         * check calls the user's predicate -- whose safepoints land here).
         * [INV-PROPERTY] A fiber in WAIT is never at a scheduling point: a
         * yield here makes the worker classify it as parked and retire it
         * to DESC, while its wake was already consumed by the commit and its
         * condition is true -- nothing is left to dispatch it (registry
         * 221.1, park core). The flag stays raised; the fiber yields at its
         * next safepoint, once the commit has returned or parked it. */
        if (nova_park_state_load(mco_running()) == NOVA_PARK_WAIT) return;
        __atomic_store_n(_nova_preempt_ptr, 0, __ATOMIC_RELAXED);
        nova_fiber_yield();
    }
}

/* ---- Built-in `Time` effect operations ----
 *
 * Defined here because the default handler needs nova_fiber_yield +
 * nova_supervised_step + _nova_active_scope, all of which require
 * NovaFiberQueue to be complete. Declarations are in effects.h.
 */

/* Plan 22 Ф.6 + F2: monotonic clock в миллисекундах.
 *
 * libuv mandatory (см. `#error` в начале fibers.h). uv_hrtime() —
 * наносекунды через QueryPerformanceCounter на Windows,
 * clock_gettime(CLOCK_MONOTONIC) на POSIX. Sub-ms precision,
 * monotonic guarantee, не подвержен NTP/wall-clock jumps.
 *
 * Возвращает миллисекунды (nova_int = int64_t). Epoch — реализация-
 * зависимый. Только дельты значимы. */
static inline int64_t _nova_monotonic_ms(void) {
    return (int64_t)(uv_hrtime() / 1000000ULL);
}

/* Plan 65 Ф.12.2 / D124: monotonic clock в наносекундах для типа Monotonic.
 *
 * Same underlying source as _nova_monotonic_ms (uv_hrtime).
 *
 * Windows: QueryPerformanceCounter normalised к ns через
 *   QueryPerformanceFrequency (libuv handles 32→64-bit overflow
 *   guard internally — см. uv__hrtime_win32 в libuv/src/win/util.c).
 * macOS: mach_absolute_time + mach_timebase_info.
 * Linux: clock_gettime(CLOCK_MONOTONIC).
 *
 * Returns int64_t (Nova-side Monotonic.nanos field is i64). Overflow при
 * процесс-uptime > ~292 years — пренебрежимо. */
static inline int64_t time_monotonic_ns(void) {
    return (int64_t)uv_hrtime();
}

/* [M-time-default-handler-not-wallclock] / D316 amend (2026-07-06):
 * настоящий wall-clock unix epoch в миллисекундах для default (боевого,
 * без `with Time = handler {...}`) обработчика Time.now_unix_ms().
 *
 * До фикса default-путь возвращал _nova_monotonic_ms() (uptime процесса,
 * epoch реализация-зависим — НЕ unix epoch), что ломало любой боевой код,
 * читающий Timestamp.now() как настоящее календарное время (логи, TTL,
 * сравнение с внешними timestamp'ами).
 *
 * uv_gettimeofday(uv_timeval64_t*) — libuv wall-clock (gettimeofday на
 * POSIX, аналог на Windows), tv_sec — секунды с unix epoch (int64_t),
 * tv_usec — микросекунды (int32_t). Возвращает 0 при успехе; libuv-реализация
 * этого вызова не имеет документированных failure-путей на
 * поддерживаемых платформах — при (теоретическом) сбое возвращаем 0
 * вместо undefined tv, а не abort (Time.now_unix_ms() ambient — не должен
 * валить процесс). */
static inline int64_t time_wall_unix_ms(void) {
    uv_timeval64_t tv;
    if (uv_gettimeofday(&tv) != 0) {
        return 0;
    }
    return (int64_t)tv.tv_sec * 1000 + (int64_t)tv.tv_usec / 1000;
}

/* Plan 175.1 (D316 amend + D321, 2026-07-10): system-local UTC offset in
 * seconds — closes [M-175.1-local-offset-effect-op]. Owner decision:
 * the machine's configured timezone MUST be reachable from Nova.
 *
 * This is the offset a fresh `Timestamp.now()` would observe RIGHT NOW
 * (DST already folded in where applicable) — not a fixed standard-time
 * offset. It is ONLY a numeric offset: no implicit `TimeZone`/`Fixed`
 * substitution is introduced anywhere — civil-time (`std/time/civil`)
 * still requires an EXPLICIT zone everywhere (D319 R1 unchanged);
 * `Offset.local()` (std/time/civil/offset.nv) is the explicit Nova-side
 * query wrapping this hook (java.time `ZoneId.systemDefault()` /
 * Temporal `Now.timeZoneId()` class of operation — explicit, not an
 * ambient default). */
#if defined(_WIN32)
#  ifndef WIN32_LEAN_AND_MEAN
#    define WIN32_LEAN_AND_MEAN
#  endif
#  include <windows.h>
static inline int64_t time_local_offset_sec(void) {
    TIME_ZONE_INFORMATION tzi;
    DWORD rc = GetTimeZoneInformation(&tzi);
    /* `Bias`/`*Bias` are MINUTES to ADD to local time to get UTC
     * (UTC == local + Bias) => offset-from-UTC == -(Bias [+ DST bias]). */
    LONG bias = tzi.Bias;
    if (rc == TIME_ZONE_ID_DAYLIGHT) {
        bias += tzi.DaylightBias;
    } else if (rc == TIME_ZONE_ID_STANDARD) {
        bias += tzi.StandardBias;
    }
    /* TIME_ZONE_ID_UNKNOWN (no DST rule for this zone) — raw Bias only. */
    return (int64_t)(-bias) * 60;
}
#else
#  include <time.h>
static inline int64_t time_local_offset_sec(void) {
    time_t now = time(NULL);
    struct tm local_tm;
    localtime_r(&now, &local_tm);
    /* `tm_gmtoff` (BSD/glibc/macOS-libc extension, present on every
     * Nova-supported POSIX target) — seconds EAST of UTC, DST already
     * folded in by localtime_r. */
    return (int64_t)local_tm.tm_gmtoff;
}
#endif

/* ─── Plan 22 Ф.4: libuv-based fiber-sleep ─── */
/* uv.h + eventloop.h уже подключены выше в этом файле. */

/* Plan 22 Ф.8: state-machine для sleep'а. Убирает busy-loop
 * `while !handle_closed uv_run NOWAIT` через async-close contract
 * D93 (stop_cb возвращает ASYNC, wake придёт из close_cb).
 *
 * Lifecycle:
 *   normal path:
 *     START → uv_timer_init/start → stage=PENDING → register_pending → park
 *     (timer fires)
 *       → _nova_sleep_timer_cb: stage=CLOSING, uv_close(close_cb)
 *         (НЕ wake — fiber всё ещё parked)
 *       (close_cb fires асинхронно в ближайшем uv_run pass'е)
 *       → _nova_sleep_close_cb: stage=CLOSED, wake parked fiber
 *       → fiber resumes, sanity-check stage == CLOSED, unregister + return
 *
 *   cancel path:
 *     cancel_all_pending → _nova_sleep_stop_cb: stage=CLOSING,
 *         uv_timer_stop + uv_close(close_cb), return ASYNC
 *       (cancel_all_pending видит ASYNC → НЕ unpark'ает)
 *       (close_cb fires асинхронно)
 *       → _nova_sleep_close_cb: stage=CLOSED, wake parked fiber
 *       → fiber resumes, scope->cancel_requested == true → throw
 *
 * Ключевая идея: один park, никто не wake'ает fiber пока handle полностью
 * не closed. R7 «no busy-loops anywhere» полностью enforced. */

typedef enum {
    /* Legacy stages (bootstrap path _nova_sleep_via_libuv) */
    NOVA_SLEEP_PENDING = 0,   /* timer armed, fiber parked */
    NOVA_SLEEP_CLOSING = 1,   /* uv_close issued, awaiting close_cb */
    NOVA_SLEEP_CLOSED  = 2,   /* close_cb fired — safe to wake fiber */

    /* Plan 83.11 Ф.3 driver-path stages — single-mutator (driver thread).
     * Port Tokio TimerEntry pattern (tokio/src/runtime/time/entry.rs). */
    NOVA_SLEEP_DRV_NEW         = 10, /* allocated, not yet on driver loop */
    NOVA_SLEEP_DRV_ARMED       = 11, /* uv_timer started, in scope.armed_list */
    NOVA_SLEEP_DRV_FIRING      = 12, /* timer_cb won CAS, uv_close in flight */
    NOVA_SLEEP_DRV_CANCEL_REQ  = 13, /* cancel-job won CAS, uv_close in flight */
    NOVA_SLEEP_DRV_CLOSED      = 14, /* close_cb fired — wake fiber */
} NovaSleepStage;

/* Plan 83.11 Ф.3.A v3 (Option A): wait_state moved into nova_sched_state.
 * pending_wake[] counter integrated в generic park/wake API. Sleep no longer
 * needs sleep-specific state machine — generic park_until handles race. */

typedef struct NovaSleepState {
    NovaFiberQueue*  scope;
    int              slot;
    uint64_t         start_ns;
    uint64_t         duration_ms;
    uv_timer_t       timer;
    /* Plan 83.4.1 (2026-05-23): atomic stage — read с ACQUIRE из
     * park-predicate, write с RELEASE из timer_cb/close_cb. Защищает
     * от инверсии visibility между worker, owning loop'а и worker'ом,
     * resumeющим fiber после wake. На x86 — no extra cost; на ARM —
     * корректные fence-ы.
     *
     * Plan 83.11 Ф.3: same atomic also used for driver-path stages
     * (NOVA_SLEEP_DRV_*). Single-mutator (driver thread) — CAS only
     * for race ARMED→FIRING vs ARMED→CANCEL_REQ. Worker ACQUIRE-loads. */
    nova_atomic_int  stage;   /* NovaSleepStage values */

    /* Plan 83.11 Ф.3: driver-path specific fields. */
    int                       wait_mark;       /* deadline count at sleep entry */
    NovaOwnerTicket           owner;
    NovaFiberQueue*           cancel_scope;    /* supervised scope (для armed_list) */
    struct NovaSleepState*    next_in_scope;   /* singly-linked, driver-only */
    struct NovaSleepState**   pprev_in_scope;  /* O(1) unlink — pointer to predecessor's next */
    /* Vela В2: THE WAITER'S POINTER, captured when the sleep is armed. The
     * close_cb wakes by it (nova_goready) -- not through the slot, where a
     * reused slot would name another fiber. Alive until the wake: the
     * fiber does not leave park_until before CLOSED, one close_cb comes
     * for one st, and the close_cb wakes BEFORE it publishes CLOSED
     * (nova_goready_publish, nova_sched.h) -- after CLOSED the fiber may
     * return, die and have its memory reused. */
    mco_coro*                 expected_co;
    /* [221.1 #2046] driver-global armed-sleep list for the overdue-timer
     * watchdog (driver.c) — separate from the per-cancel-scope list above;
     * driver-thread only. wd_due_ms is captured at arm time (uv_now + ms)
     * so the watchdog never reads libuv-private timer internals (the timer
     * heap and QUEUE are not portable public API). */
    struct NovaSleepState*    wd_next;
    struct NovaSleepState**   wd_pprev;   /* O(1) unlink, same idiom as above */
    uint64_t                  wd_due_ms;
    /* Vela В2: the identity of the CANCEL_TIMER job the sleeper queued
     * against this sleep (the job's own address), NULL when it queued
     * none. The job outlives the frame it was queued from -- the fiber
     * leaves once another path closed the timer -- so the driver resolves
     * the job's node through its armed list and this identity, never
     * through the bare pointer (driver.c, _nova_driver_handle_cancel_timer). */
    void*                     cancel_job;
} NovaSleepState;

/* D316: libuv uses whole loop milliseconds (possibly a coarse clock).
 * Even with a fresh loop time, a callback can arrive before Monotonic
 * has advanced by the requested duration. Round only the elapsed interval
 * down, so a fractional remainder still waits one tick. */
static inline uint64_t _nova_sleep_remaining_ms(uint64_t start_ns, uint64_t ms) {
    uint64_t elapsed = (uv_hrtime() - start_ns) / 1000000ULL;
    return elapsed < ms ? ms - elapsed : 0;
}

/* On the owning loop, keep the same handle and cancellation registration
 * until natural expiry wins. A queued cancel can still close the timer. */
static inline uint64_t _nova_sleep_rearm_early(NovaSleepState* st, uv_timer_cb cb) {
    uint64_t left = _nova_sleep_remaining_ms(st->start_ns, st->duration_ms);
    if (left) {
        int rc = nova_timer_start_rel(&st->timer, cb, left);
        if (rc != 0) {
            fprintf(stderr, "nova: FATAL sleep timer rearm failed: %s\n", uv_strerror(rc));
            abort();
        }
    }
    return left;
}

/* Forward-decl close_cb для использования в timer_cb / stop_cb. */
static void _nova_sleep_close_cb(uv_handle_t* h);

/* Timer fired: инициировать close. НЕ wake'аем fiber — wake придёт из
 * close_cb когда handle полностью released. */
static void _nova_sleep_timer_cb(uv_timer_t* h) {
    NovaSleepState* st = (NovaSleepState*)h->data;
    if (nova_aint_load(&st->stage) != NOVA_SLEEP_PENDING) return;
    if (_nova_sleep_rearm_early(st, _nova_sleep_timer_cb)) return;
    /* Plan 83.4.1: CAS PENDING → CLOSING; защита от race со stop_cb. */
    int32_t expected = NOVA_SLEEP_PENDING;
    if (!nova_aint_cas(&st->stage, &expected, NOVA_SLEEP_CLOSING)) {
        return;  /* stop_cb уже инициировал close */
    }
    uv_close((uv_handle_t*)h, _nova_sleep_close_cb);
}

/* The publication half of the libuv sleep's wake: CLOSED is what the
 * sleeper's park predicate reads. */
static void _nova_sleep_publish_libuv_closed(void* ctx) {
    nova_aint_store(&((NovaSleepState*)ctx)->stage, NOVA_SLEEP_CLOSED);
}

/* Close completed — handle fully released. Wake parked fiber.
 *
 * The wake comes FIRST and the publication LAST, as in the driver's
 * close_cb (Vela В2, nova_goready_publish in nova_sched.h). The sleeper
 * leaves on the predicate CLOSED without taking any wake, so with CLOSED
 * published first this callback then read a coroutine whose fiber had
 * already returned, died and had its memory reused. Narrower here than
 * on the driver: this runs on the sleeper's own loop thread, so the fiber
 * is ahead of the callback only after a wake from another thread took it
 * out of its park early (the cancel walk's bare wake) and its re-check
 * found CLOSED. Everything read from the node -- scope, slot, waiter --
 * is read before the publication, while the fiber cannot have left; the
 * waiter is taken from the wait registry, the proof that the fiber is
 * inside this wait. A cell that names another fiber, or none: the fiber
 * has not joined yet (it will find CLOSED at its own re-check) or has
 * left -- the publication alone is its whole wake. */
static void _nova_sleep_close_cb(uv_handle_t* h) {
    NovaSleepState* st = (NovaSleepState*)h->data;
    NovaFiberQueue* scope = st->scope;
    int slot = st->slot;
    mco_coro* expected = st->expected_co;
    mco_coro* waiter = NULL;
    if (scope && slot >= 0 &&
        slot < __atomic_load_n(&scope->count, __ATOMIC_ACQUIRE)) {
        NovaSchedState* sst = nova_sched_find_state(scope);
        if (sst && slot < nova_sched_cap_acq(sst)) {
            mco_coro** cell = nova_sched_parked_co_at(sst, slot);
            if (cell) {
                nova_sched_wait_lock(sst);
                if (__atomic_load_n(cell, __ATOMIC_ACQUIRE) == expected)
                    waiter = expected;
                nova_sched_wait_unlock(sst);
            }
        }
    }
    if (waiter) {
        nova_goready_publish(waiter, _nova_sleep_publish_libuv_closed, st);
    } else {
        _nova_sleep_publish_libuv_closed(st);
    }
}

/* Plan 83.4.1 park-predicate: park-until возвращается ТОЛЬКО когда
 * close_cb отработал и stage == NOVA_SLEEP_CLOSED. ACQUIRE-load
 * парный с RELEASE-store в close_cb. */
static nova_bool _nova_sleep_stage_is_closed(void* ctx) {
    NovaSleepState* st = (NovaSleepState*)ctx;
    return nova_aint_load(&st->stage) == NOVA_SLEEP_CLOSED;
}

/* stop_cb для cancel-integration (D93 Ф.8 ASYNC contract).
 * Идемпотентен — handle может уже быть closing'ом из timer_cb path.
 * Возвращает NOVA_STOP_ASYNC — cancel_all_pending НЕ unpark'нет нас,
 * wake придёт из close_cb. */
static NovaStopMode _nova_sleep_stop_cb(void* handle) {
    uv_timer_t* timer = (uv_timer_t*)handle;
    NovaSleepState* st = (NovaSleepState*)timer->data;
    /* Plan 83.4.1: CAS PENDING → CLOSING; защита от race с timer_cb. */
    int32_t expected = NOVA_SLEEP_PENDING;
    if (nova_aint_cas(&st->stage, &expected, NOVA_SLEEP_CLOSING)) {
        /* Plan 83.10.2 (2026-05-26): cross-thread safe dispatch.
         * timer->loop may not be the current thread's loop under armed M:N
         * (timer was created on the worker's loop, but cancel fires on main).
         * uv_timer_stop + uv_close from a foreign thread are libuv UB — they
         * silently corrupt the handle list or miss the close_cb entirely,
         * leaving the fiber parked forever → TIMEOUT.
         *
         * Fix: defer close to timer->loop's thread via async dispatch.
         * uv_close implies uv_timer_stop — explicit stop is not needed. */
        nova_loop_defer_close(timer->loop, (uv_handle_t*)timer, _nova_sleep_close_cb);
    }
    /* else: timer_cb уже инициировал close — wake придёт из close_cb. */
    return NOVA_STOP_ASYNC;
}

/* No-op timer callback для main-flow uv_run waits (Plan 22 Ф.6).
 * F1 reverted: state-machine refactor вызывал hang в parallel runs. */
static void _nova_main_wait_timer_cb(uv_timer_t* h) { (void)h; }

/* Fiber-context sleep через uv_timer_t + park/wake — Ф.8 state-machine.
 * Production-grade: нулевой CPU overhead, immediate cancel, никаких
 * busy-loop'ов. R7 fully enforced. */
static inline void _nova_sleep_via_libuv(NovaFiberQueue* scope, int slot,
                                          nova_int ms) {
    /* FIX 83.10.2 (Race 2a/2b): Get the parent (supervised) scope whose
     * cancel_requested is set by tok.cancel(). `scope` is the WORKER scope
     * in M:N mode; cancel_requested on the worker scope is NEVER set.
     * The supervised scope is accessible via the fiber's SpawnCtxBase. */
    NovaFiberQueue* cancel_scope = scope;  /* fallback: single-thread mode */
    {
        mco_coro* _rc = mco_running();
        if (_rc) {
            NovaSpawnCtxBase* _base = (NovaSpawnCtxBase*)mco_get_user_data(_rc);
            if (_base && _base->_nova_parent_scope) {
                cancel_scope = (NovaFiberQueue*)_base->_nova_parent_scope;
            }
        }
    }
    /* FIX 83.10.2 (Race 2a): Early-exit — parent scope already cancelled
     * BEFORE we start the timer. [M-178-server-graceful-deadline] amend
     * (Plan 173 Ф.3, 2026-07-12): the original fix just returned here
     * ("fiber will complete normally") — that is precisely the leak this
     * amendment closes: returning success lets the fiber run its remaining
     * body instead of unwinding via cancel-throw, same class of bug as the
     * post-park gap fixed below. Throw here too (shield-aware, matching
     * nova_fiber_yield), so a fiber that calls `Time.sleep` AFTER its scope
     * was already cancelled unwinds immediately instead of skipping the
     * sleep silently. */
    if (nova_abool_load(&cancel_scope->cancel_requested)) {
        nova_sched_wait_cancelled(cancel_scope);
        return;
    }
    /* [221.1 №2060] the same for the cancel of a `supervised` block this
     * sleep is written DIRECTLY in the body of: delivered before this sleep
     * registered, it waits on the owner's slot (the pre-cancel latch). */
    if (nova_sched_pre_cancelled(scope, slot)) {
        if (nova_abool_load(&cancel_scope->cancel_requested)) {
            nova_sched_wait_cancelled(cancel_scope);
        } else {
            nova_sched_wait_interrupt_note(scope, slot, 0);
        }
        return;
    }
    /* [221.1 №2060] what the deadline-interrupt count of this slot is
     * BEFORE the sleep registers (nova_sched.h). */
    int _nv_wm = nova_sched_wait_mark(scope, slot);
    NovaSleepState st = { .scope = scope, .slot = slot };
    nova_aint_init(&st.stage, NOVA_SLEEP_PENDING);
    int rc = uv_timer_init(nova_current_loop(), &st.timer);
    if (rc != 0) {
        fprintf(stderr, "nova: FATAL uv_timer_init failed: %s\n", uv_strerror(rc));
        abort();  /* Plan 22 Ф.6: timer_init fails только при OOM либо
                   * loop corruption — это runtime bug, не recoverable. */
    }
    st.timer.data = &st;
    st.expected_co = mco_running();
    st.start_ns = uv_hrtime();
    st.duration_ms = (uint64_t)ms;
    rc = nova_timer_start_rel(&st.timer, _nova_sleep_timer_cb, st.duration_ms);
    if (rc != 0) {
        fprintf(stderr, "nova: FATAL uv_timer_start failed: %s\n", uv_strerror(rc));
        uv_close((uv_handle_t*)&st.timer, NULL);
        abort();
    }
    /* Register для cancel-wake (D93). stop_cb тоже initiates close — wake
     * придёт из close_cb. */
    nova_sched_register_pending(scope, slot, &st.timer, _nova_sleep_stop_cb);
    /* FIX 83.10.2 (Race 2b): Post-register cancel check.
     *
     * Window: cancel fired BETWEEN early-exit (2a) and register_pending.
     * cancel_worker_fibers saw stop_cb=NULL → did nothing. Without this
     * fix, the fiber would park and sleep the full ms uncancelled.
     *
     * Fix: re-check cancel_requested on the PARENT scope AFTER registering.
     * If true, self-initiate close via CAS (PENDING→CLOSING). We are on the
     * worker's loop thread (fiber runs inside uv_run worker step), so direct
     * uv_close is safe here. The CAS is idempotent: if cancel_worker_fibers's
     * stop_cb already fired first, we lose the CAS and do nothing — stop_cb
     * already initiated close; close_cb will wake us anyway. */
    if (nova_abool_load(&cancel_scope->cancel_requested)) {
        int32_t expected = NOVA_SLEEP_PENDING;
        if (nova_aint_cas(&st.stage, &expected, NOVA_SLEEP_CLOSING)) {
            /* We won the CAS — stop the timer now; close_cb wakes fiber. */
            uv_close((uv_handle_t*)&st.timer, _nova_sleep_close_cb);
        }
        /* else: stop_cb already won CAS; close_cb will wake us. */
    }
    /* Plan 83.4.1: park-until — возвращается только когда stage==CLOSED.
     * Под M:N drain-quiescence-wake мог разбудить park до завершения
     * close_cb; park_until re-park'нется и подождёт реального close_cb.
     * Никакого FATAL-check'а больше не нужно — by construction. */
    nova_sched_park_until(scope, slot, _nova_sleep_stage_is_closed, &st);
    nova_sched_unregister_pending(scope, slot);
    /* [221.1 №2060] interrupted by the cancel or the deadline of a
     * `supervised` block this sleep is written directly in the body of: the
     * same CANCEL a spawned child's sleep throws below, for the same reason. */
    if (nova_abool_load(&cancel_scope->cancel_requested)) {
        nova_sched_wait_cancelled(cancel_scope);
    }
    nova_sched_wait_interrupt_note(scope, slot, _nv_wm);

    /* [M-178-server-graceful-deadline] fix (Plan 173 Ф.3, 2026-07-12): see the
     * identical comment in _nova_sleep_via_driver above — CLOSED wakes on
     * BOTH natural timer expiry and a cooperative-cancel early-close, and
     * this legacy (non-driver) path silently treated both the same,
     * dropping the cancel-throw a spawned child needs to actually unwind
     * instead of running its remaining body to completion. */
    if (nova_abool_load(&cancel_scope->cancel_requested)) {
        nova_sched_wait_cancelled(cancel_scope);
    }
}

/* ─── Plan 83.3 Ф.1: `Blocking`-эффект → libuv threadpool offload ───
 *
 * Genuinely-blocking работа (FFI в блокирующие C-библиотеки, syscall'ы
 * вне uv_fs) выполненная инлайн на worker'е пинит весь worker — теряется
 * один `P` (Plan 83 §3 П1/П2). Решение: увести работу в libuv threadpool
 * (uv_queue_work), запарковать fiber, освободить worker.
 *
 * Переиспользует park/wake D93 (тот же путь, что Time.sleep). Отличие от
 * sleep: uv_work_t — это REQUEST, не handle → не нужен uv_close-dance.
 * После after_work_cb libuv с request'ом закончил.
 *
 * Lifecycle:
 *   START → uv_queue_work → register_pending → park
 *     (work_cb на threadpool-потоке делает блокирующую работу)
 *     → after_work_cb на loop'е worker'а-владельца: done=true, wake
 *     → fiber резюмится, sanity-check done, unregister + return
 *   cancel:
 *     cancel_all_pending → stop_cb: uv_cancel (отменяет ТОЛЬКО
 *       не-стартовавшую работу), return ASYNC
 *     → after_work_cb всё равно отработает (status=UV_ECANCELED либо 0)
 *       → wake; fiber видит cancel_requested → throw
 *
 * V1-контракт (D50, Plan 83.3 Ф.2): `fn` — LEAF: FFI/syscall без
 * GC-аллокации и без вызовов обратно в Nova-рантайм (work_cb идёт на
 * потоке, не зарегистрированном в Boehm и не являющемся fiber'ом). */

/* Tagged for the same reason as `struct NovaFiberQueue` above (driver.h
 * forward-declares `struct NovaBlockingState;`; gcc 14+ treats that and an
 * anonymous-struct typedef as distinct types). */
typedef struct NovaBlockingState {
    NovaFiberQueue*  scope;
    int              slot;
    uv_work_t        work;
    void           (*fn)(void*);  /* leaf-работа (V1) */
    void*            arg;
    /* Plan 83.4.1: atomic done — RELEASE-store в after_work_cb (workpool
     * thread/owner loop), ACQUIRE-load в park-predicate (worker resume'я
     * fiber'а). На x86 — no extra cost; на ARM — корректные fences. */
    nova_atomic_bool done;
    /* Vela В2: the waiter's pointer. after_work_cb wakes by it, not through
     * the slot: a wake through a slot reaches whoever is registered there,
     * and the pointer reaches the fiber that submitted the work. */
    mco_coro*        waiter;
} NovaBlockingState;

/* Выполняется на потоке libuv threadpool. НЕ Boehm-registered, НЕ fiber.
 * V1: `fn` обязан быть leaf (см. контракт выше). */
static void _nova_blocking_work_cb(uv_work_t* req) {
    nova_pool_slot_enter();
    NovaBlockingState* st = (NovaBlockingState*)req->data;
    st->fn(st->arg);
}

/* Выполняется обратно на loop'е submitting worker'а (libuv threadpool
 * процесс-глобален, after_work_cb приходит на тот loop, что submit'ил).
 * Будит запаркованный fiber. `status` == UV_ECANCELED если работа была
 * отменена до старта — fiber всё равно будится (сам проверит cancel).
 * Vela В2: wake by pointer, with the registry as the proof that the waiter
 * is the fiber that submitted the work (no token is left on a fiber that
 * is not waiting: a work that finishes before its fiber parks is seen by
 * the fiber's own re-check of `done`). */
static void _nova_blocking_after_cb(uv_work_t* req, int status) {
    (void)status;
    NovaBlockingState* st = (NovaBlockingState*)req->data;
    nova_abool_store(&st->done, true);  /* Plan 83.4.1: RELEASE */
    nova_sched_wake_expected(st->scope, st->slot, st->waiter);
}

/* Plan 83.4.1 park-predicate для park-until — возвращается ТОЛЬКО когда
 * after_work_cb отработал и опубликовал done=true. ACQUIRE-load парный
 * с RELEASE-store в after_work_cb. */
static nova_bool _nova_blocking_is_done(void* ctx) {
    NovaBlockingState* st = (NovaBlockingState*)ctx;
    return nova_abool_load(&st->done);
}

/* stop_cb для cancel-integration (D93 ASYNC contract). uv_cancel
 * отменяет работу ТОЛЬКО если она ещё не подхвачена threadpool-потоком;
 * in-flight C-вызов непрозрачен и доводится до конца — industry-standard
 * (Go не прерывает блокирующий cgo, tokio не отменяет running
 * spawn_blocking). В обоих случаях after_work_cb отработает → wake. */
static NovaStopMode _nova_blocking_stop_cb(void* handle) {
    uv_work_t* req = (uv_work_t*)handle;
    uv_cancel((uv_req_t*)req);  /* best-effort; result игнорируем */
    return NOVA_STOP_ASYNC;
}

/* Fiber-context blocking offload. Уводит leaf-блокирующую `fn` на libuv
 * threadpool, паркует fiber, освобождает worker до завершения работы.
 * PRECONDITION: вызывается из fiber-контекста (scope/slot валидны).
 *
 * Plan 83.11 Ф.4: routes via driver UV loop when driver is started.
 * Driver receives ARM_BLOCKING job, calls uv_queue_work on its own loop.
 * after_work_cb fires on driver thread → done=true + nova_goready(waiter).
 *
 * Wake-before-park race covered by park_until fast-path predicate check:
 * if done=true before park_until is reached, returns immediately. */
static inline void nova_blocking_offload_impl(NovaFiberQueue* scope, int slot,
        void (*fn)(void*), void* arg, bool interruptible) {
    NovaBlockingState st = { .scope = scope, .slot = slot, .fn = fn, .arg = arg };
    st.waiter = mco_running();
    nova_abool_init(&st.done, false);
    st.work.data = &st;

    /* Plan 83.11 Ф.4 fix: pre-init SchedState BEFORE submitting the driver job.
     * Under Ф.4 the after_work_cb (and thus nova_sched_wake) runs on the DRIVER
     * thread, so it can fire between job-submission and register_pending — while
     * scope->sched_state is still NULL. nova_sched_wake would then call
     * nova_sched_find_state → NULL → silently drop BOTH the pending_wake delivery
     * AND the parked CAS, risking a lost wakeup. Allocating the state here
     * guarantees a cross-thread wake always lands. Same rationale and contract as
     * _nova_sleep_via_driver, which pre-inits via nova_sched_get_state for the
     * identical Ф.3 race. Harmless for the legacy worker-loop branch. */
    nova_sched_get_state(scope);

    if (nova_driver_is_started()) {
        /* Plan 83.11 Ф.4: route via centralized driver UV loop. */
        NovaDriverJob* job = (NovaDriverJob*)malloc(sizeof(NovaDriverJob));
        if (!job) {
            fprintf(stderr, "nova: FATAL nova_blocking_offload: malloc job failed\n");
            abort();
        }
        job->kind = NOVA_DRV_JOB_ARM_BLOCKING;
        job->u.arm_blocking.st   = &st;
        job->u.arm_blocking.work = fn;
        job->u.arm_blocking.arg  = arg;
        if (nova_driver_submit_job(job) != 0) {
            free(job);
            fprintf(stderr, "nova: FATAL nova_blocking_offload: submit_job failed\n");
            abort();
        }
    } else {
        /* Legacy path: worker's UV loop (bootstrap / pre-driver). */
        int rc = uv_queue_work(nova_current_loop(), &st.work,
                               _nova_blocking_work_cb, _nova_blocking_after_cb);
        if (rc != 0) {
            fprintf(stderr, "nova: FATAL uv_queue_work failed: %s\n",
                    uv_strerror(rc));
            abort();
        }
    }

    /* Register для cancel-wake (D93). uv_cancel is thread-safe for work
     * requests; works for both driver-loop and worker-loop paths. */
    if (interruptible) nova_sched_register_pending(scope, slot, &st.work, _nova_blocking_stop_cb);
    /* Plan 83.4.1: park-until — возвращается только когда after_work_cb
     * установил done=true. Fast-path predicate check handles wake-before-park
     * race (if done=true already, returns immediately without yielding). */
    nova_sched_park_until(scope, slot, _nova_blocking_is_done, &st);
    if (interruptible) nova_sched_unregister_pending(scope, slot);
}

static inline void nova_blocking_offload(NovaFiberQueue* scope, int slot,
                                          void (*fn)(void*), void* arg) {
    nova_blocking_offload_impl(scope, slot, fn, arg, true);
}

/* Plan 83.11 Ф.3: predicate для park_until — Acquire-load packed_state.
 * Returns true when driver's close_cb wrote NOVA_SLEEP_DRV_CLOSED. */
static nova_bool _nova_sleep_drv_state_is_closed(void* ctx) {
    NovaSleepState* st = (NovaSleepState*)ctx;
    return nova_aint_load(&st->stage) == NOVA_SLEEP_DRV_CLOSED;
}

/* Plan 83.11 Ф.3: driver-path sleep — closes [M-83.10.4-iso-cancel-startup-race].
 *
 * Architecture: worker submits ARM_SLEEP job to driver thread. Driver creates
 * uv_timer_t on its own loop, links into scope.armed_sleeps_head list, transitions
 * state NEW→ARMED. On timer_cb (natural fire) or cancel_scope job (tok.cancel()),
 * driver CAS ARMED→{FIRING,CANCEL_REQ}, uv_close. close_cb stores CLOSED + wakes
 * worker fiber via existing dispatch_ready cross-thread path.
 *
 * Single-mutator (driver thread) для ALL state transitions eliminates the three-
 * load race that Plan 83.10.5 Tactical couldn't fix. Cross-thread visibility
 * trivial: worker ACQUIRE-loads packed_state at park_until predicate.
 *
 * Port Tokio TimerEntry pattern (tokio/src/runtime/time/entry.rs). */
static inline void _nova_sleep_via_driver(NovaFiberQueue* scope, int slot,
                                          nova_int ms) {
    /* Derive cancel_scope (parent supervised) — same logic as _nova_sleep_via_libuv. */
    NovaFiberQueue* cancel_scope = scope;
    {
        mco_coro* _rc = mco_running();
        if (_rc) {
            NovaSpawnCtxBase* _base = (NovaSpawnCtxBase*)mco_get_user_data(_rc);
            if (_base && _base->_nova_parent_scope) {
                cancel_scope = (NovaFiberQueue*)_base->_nova_parent_scope;
            }
        }
    }

    /* Race 2a early-exit — still useful as cheap fast-path. Если cancel уже
     * fired, even submitting ARM_SLEEP job is wasted work.
     * [M-178-server-graceful-deadline] amend (Plan 173 Ф.3, 2026-07-12):
     * throw here too, shield-aware — same reasoning as the identical
     * amendment in _nova_sleep_via_libuv above. */
    if (nova_abool_load(&cancel_scope->cancel_requested)) {
        nova_sched_wait_cancelled(cancel_scope);
        return;
    }
    /* [221.1 #2050] A cancel delivered to a lexically enclosing
     * `supervised(cancel:)` BEFORE this sleep registered never set
     * `cancel_scope` (the fiber's spawn-time parent — not that block,
     * D439) and, with nothing parked, interrupted nothing: the sleep ran
     * its full term. The latch says the request is waiting for this very
     * slot. This sleep arms no `register_pending` handle (driver timer
     * state instead), so it is consulted here; the outcome is the one a
     * sleep has when a delivered cancel wakes it.
     *
     * [221.1 №2060] That outcome is a CANCEL throw, not a return: the sleep
     * of a spawned child whose scope was cancelled throws after its wake
     * (below), and D442 promises a direct-body operation "is interrupted
     * exactly like a registered spawn'd child would be". Returning let the
     * body run on past the cancelled sleep.
     *
     * D442: only a protected cleanup defers delivery. */
    if (nova_sched_pre_cancelled(scope, slot)) {
        if (nova_abool_load(&cancel_scope->cancel_requested)) {
            nova_sched_wait_cancelled(cancel_scope);
        } else {
            nova_sched_wait_interrupt_note(scope, slot, 0);
        }
        return;
    }
    int _nv_wm = nova_sched_wait_mark(scope, slot);

    /* NovaSleepState на coroutine stack — fiber parked while driver dereferences,
     * stack stays alive до park_until exits with CLOSED state. */
    NovaSleepState st;
    memset(&st, 0, sizeof(st));
    st.scope = scope;
    st.slot = slot;
    st.cancel_scope = cancel_scope;
    st.wait_mark = _nv_wm;
    nova_aint_init(&st.stage, NOVA_SLEEP_DRV_NEW);

    /* Plan 83.11 Phase A fix: pre-initialize SchedState BEFORE ARM_SLEEP submission.
     *
     * nova_sched_wake (called from close_cb on the driver thread) uses
     * nova_sched_find_state — a pure pointer-deref that returns NULL if the
     * state has not yet been created. If the timer fires (or is cancelled via
     * CANCEL_SCOPE) BEFORE this fiber first calls nova_sched_park (which lazily
     * creates the state via nova_sched_get_state), nova_sched_wake silently
     * drops both the pending_wake delivery AND the parked CAS. The fiber then
     * parks with no pending_wake recorded → nobody wakes it → permanent hang.
     *
     * Fix: ensure the state (including pending_wake[]) is allocated now, while
     * we are still on the fiber thread and before the ARM_SLEEP job is queued.
     * After this call nova_sched_find_state will always return non-NULL for this
     * scope, and close_cb → nova_sched_wake can safely set pending_wake[slot]. */
    nova_sched_get_state(scope);

    /* Plan 83.11 Phase B2: capture fiber pointer for close_cb mismatch detection. */
    st.expected_co = mco_running();

    /* Submit ARM_SLEEP job to driver. malloc + driver frees после processing. */
    NovaDriverJob* job = (NovaDriverJob*)malloc(sizeof(NovaDriverJob));
    if (!job) {
        fprintf(stderr, "nova: _nova_sleep_via_driver: malloc job failed\n");
        return;  /* sleep skipped — fiber wakes immediately */
    }
    st.owner = nova_owner_arm(nova_owner_generation(
        (NovaSpawnCtxBase*)mco_get_user_data(st.expected_co)));
    job->kind = NOVA_DRV_JOB_ARM_SLEEP;
    job->u.arm_sleep.st = &st;
    job->u.arm_sleep.ms = (uint64_t)ms;
    if (nova_driver_submit_job(job) != 0) {
        nova_owner_disarm(st.owner);
        /* Driver not started or shutting down — degrade gracefully. */
        free(job);
        return;
    }

    /* Plan 83.11 Phase A fix: CANCEL_SCOPE vs ARM_SLEEP ordering race.
     *
     * Race: fiber checks cancel_requested=false (fast-path above), then
     * tok.cancel() fires — sets cancel_requested=true, submits CANCEL_SCOPE
     * to driver. If CANCEL_SCOPE is dequeued and processed by the driver
     * BEFORE ARM_SLEEP (because ARM_SLEEP was submitted after CANCEL_SCOPE
     * was already queued), CANCEL_SCOPE walks the armed list and finds
     * nothing for this fiber → no close_cb → timer fires after 10s → hang.
     *
     * Fix: re-check cancel_requested AFTER ARM_SLEEP is in the driver queue.
     * If set, submit CANCEL_TIMER for this specific sleep entry. Since
     * ARM_SLEEP was submitted first, the driver's FIFO queue guarantees
     * ARM_SLEEP is processed before CANCEL_TIMER → timer exists → CAS
     * ARMED→CANCEL_REQ succeeds → close_cb fires → fiber wakes. Idempotent
     * with CANCEL_SCOPE (CAS is guarded; only one winner).
     *
     * [221.1 №2060] the same re-check for the cancel or deadline of a
     * `supervised` block this sleep is written DIRECTLY in the body of: it
     * addresses the owner's slot, and a delivery that landed between the
     * latch check at entry and the ARM_SLEEP submission found nothing armed.
     * The counts say it is waiting for this very sleep. */
    if (nova_abool_load(&cancel_scope->cancel_requested)
        || nova_sched_wait_interrupted(scope, slot, _nv_wm)) {
        NovaDriverJob* cjob = (NovaDriverJob*)malloc(sizeof(NovaDriverJob));
        if (cjob) {
            cjob->kind = NOVA_DRV_JOB_CANCEL_TIMER;
            cjob->u.cancel_timer.st = &st;
            cjob->u.cancel_timer.scope = cancel_scope;
            /* Published before the job can be processed: the driver's
             * identity check reads it under its own list (NovaSleepState.
             * cancel_job). The count keeps cancel_scope's frame alive until
             * the driver is done with it (_nova_cancel_via_driver). */
            st.cancel_job = cjob;
            nova_aint_inc(&cancel_scope->pending_driver_jobs);
            if (nova_driver_submit_job(cjob) != 0) {
                nova_driver_rollback_ack(cancel_scope);
                st.cancel_job = NULL;
                free(cjob);
                /* driver gone; stage = NEW, park predicate loops until
                 * timer fires naturally (worst-case: full sleep duration) */
            }
        }
    }

    /* Plan 83.11 Ф.3: futex-style park (post-park predicate recheck).
     *
     * Standard nova_sched_park_until has wake-before-park race for our driver
     * path: driver может close_cb fire ДО того как worker reach nova_sched_park
     * (SEQ_CST parked=true). Wake CAS parked true→false fails (still false),
     * no dispatch, fiber yields, no more wake → stuck.
     *
     * Fix (port Linux futex / Tokio AtomicWaker pattern): set parked=true
     * SEQ_CST FIRST, then re-check predicate. If pred true now (close_cb fired
     * в window), we either won CAS-clear (no wake came → return clean) or
     * lost (wake fired → must yield to consume dispatch, then exit on next
     * iteration). */
    /* Plan 83.11 Ф.3 futex park — closes wake-before-park race
     * (cas_won=93 vs 100 diag confirmed loss point).
     *
     * Pattern (port Linux futex / Tokio AtomicWaker recheck):
     *   1. fast-path pred check (close_cb fired between arm and park)
     *   2. SEQ_CST store parked=true — full fence, propagates state globally
     *   3. recheck pred AFTER barrier: если CLOSED — close_cb fired в window
     *      between step 1 and step 2
     *      - CAS clear parked true→false:
     *        - WIN: no wake raced us → return clean (no yield)
     *        - LOSE: wake fired between SEQ_CST and recheck, fiber in deque
     *          → yield to consume dispatch (avoid double-resume)
     *   4. else yield wait for wake */
    /* Plan 83.11 Ф.3.A v3 (Option A): use generic nova_sched_park_until.
     * Race-free now thanks к pending_wake[] integration в nova_sched.h. */
    nova_sched_park_until(scope, slot, _nova_sleep_drv_state_is_closed, &st);
    nova_owner_disarm(st.owner);
    /* [221.1 №2060] interrupted by the cancel or the deadline of a
     * `supervised` block this sleep is written directly in the body of. */
    if (nova_abool_load(&cancel_scope->cancel_requested)) {
        nova_sched_wait_cancelled(cancel_scope);
    }
    nova_sched_wait_interrupt_note(scope, slot, _nv_wm);

    /* After CLOSED: st unlinked from armed_list by close_cb. Fiber safe to
     * return; coroutine stack может deallocate when fiber dies.
     *
     * [M-178-server-graceful-deadline] fix (Plan 173 Ф.3, 2026-07-12): the
     * wake above is ambiguous — CLOSED fires both on natural timer expiry
     * AND on a cooperative-cancel-driven early close (nova_scope_deliver_cancel
     * → nova_scope_cancel_wake_all → this fiber's stop_cb → close_cb).
     * Every OTHER park-based suspend site (nova_fiber_yield, channels.h
     * recv/send, net.c accept/read/write) re-checks cancel_requested after
     * waking and throws — this one silently returned success either way,
     * so a spawned child's `Time.sleep` treated a cancel-wake exactly like
     * a completed sleep and ran its remaining body to completion instead of
     * unwinding. That is the root cause of the deadline/timeout + spawned-
     * child leak: `supervised(deadline:)`/`supervised(timeout:)` fires the
     * TimeoutError on time (the scope's own deadline gate in
     * nova_supervised_run_impl is independent), but the child fiber that was
     * sleeping kept running in the background instead of being unwound.
     * Same shield-aware check as nova_fiber_yield (D188 R3): a cleanup body
     * running under an active cancel-mask defers the throw (cancel stays
     * latched on the scope; sleep returns normally so `defer`/cleanup code
     * completes-by-default). */
    if (nova_abool_load(&cancel_scope->cancel_requested)) {
        nova_sched_wait_cancelled(cancel_scope);
    }
}

/* Plan 83.11 Ф.3: tok.cancel() submits CANCEL_SCOPE job to driver.
 * Called from nova_cancel_token_cancel_reason after legacy cancel paths.
 *
 * Plan 83.11 §12.31: increment scope->pending_driver_jobs BEFORE submit so the
 * scope's stack frame is kept alive by the acknowledgement fence
 * until the driver finishes dereferencing scope fields. ACQ_REL ordering on
 * the inc makes the increment observable before any thread sees the job in
 * the driver's queue (submit happens-after inc on this thread). */
static inline void _nova_cancel_via_driver(NovaFiberQueue* scope) {
    if (!nova_driver_is_started()) return;
    if (!scope) return;

    NovaDriverJob* job = (NovaDriverJob*)malloc(sizeof(NovaDriverJob));
    if (!job) {
        fprintf(stderr, "nova: _nova_cancel_via_driver: malloc job failed\n");
        return;  /* Fall through — legacy cancel paths may still catch */
    }
    job->kind = NOVA_DRV_JOB_CANCEL_SCOPE;
    job->u.cancel_scope.scope = scope;

    nova_aint_inc(&scope->pending_driver_jobs);
    if (nova_driver_submit_job(job) != 0) {
        free(job);
        /* Submit failed → roll back the increment so main doesn't wait
         * for a job that will never be processed. */
        nova_driver_rollback_ack(scope);
    }
}

/* №398 (docs/plans/221.1-bug-sweep.md К1; план 221 п.11; D442 amendment;
 * closes [M-supervised-cancel-no-interrupt-parked-accept] for the
 * `Time.sleep` case): targeted single-(scope,slot) counterpart of
 * `_nova_cancel_via_driver`.
 *
 * №2335: a direct sleep keeps the fiber's spawn parent as cancel_scope
 * across nested supervised blocks. That parent can differ from both the
 * nested scope and the worker queue where the owner parks. CANCEL_SLOT
 * selects by the latter queue and slot, independently of CANCEL_SCOPE.
 *
 * Same lifetime contract as `_nova_cancel_via_driver`: increments
 * `scope->pending_driver_jobs` (here `scope` == the OWNER scope, an
 * ancestor frame still on the stack — its own `nova_supervised_run_impl`
 * acknowledgement fence, or the fact that the root/main scope's frame lives for the
 * whole program, keeps it alive until the driver thread decrements). */
static inline void _nova_cancel_via_driver_slot(NovaFiberQueue* scope, int slot) {
    if (!nova_driver_is_started()) return;
    if (!scope || slot < 0) return;

    NovaDriverJob* job = (NovaDriverJob*)malloc(sizeof(NovaDriverJob));
    if (!job) {
        fprintf(stderr, "nova: _nova_cancel_via_driver_slot: malloc job failed\n");
        return;  /* Fall through — legacy cancel paths may still catch */
    }
    job->kind = NOVA_DRV_JOB_CANCEL_SLOT;
    job->u.cancel_slot.scope = scope;
    job->u.cancel_slot.slot = slot;

    nova_aint_inc(&scope->pending_driver_jobs);
    if (nova_driver_submit_job(job) != 0) {
        free(job);
        nova_driver_rollback_ack(scope);
    }
}

/* Default impl: context-sensitive sleep (D71 + Plan 22 F2 libuv mandatory).
 *  - In fiber: park-on-uv_timer (Plan 22 Ф.4, D93)
 *  - On main inside supervised body → drain queue + bounded uv_run.
 *  - Else (top-level, no scope) → FATAL abort (D92 implicit main-scope
 *    invariant violated).
 *
 * `ms <= 0` → single yield (compatibility with `Time.sleep(0)` idiom). */
static inline nova_unit time_sleep_ms(nova_int ms) {
    /* Plan 110.2.2.a (D188 R3 + D192): cleanup-deadline gate before
     * suspending. Если scope-cleanup shield active и deadline уже
     * exceeded — throw сразу без park'а (иначе fiber бы спал N ms
     * over budget). */
    nv_shield_check_deadline();
    if (ms <= 0) {
        if (mco_running()) {
            nova_fiber_yield();
        } else if (_nova_active_scope) {
            nova_supervised_step(_nova_active_scope);
        }
        return NOVA_UNIT;
    }
    if (mco_running()) {
        /* Plan 22 Ф.4 (D93): production path через park-on-uv_timer.
         * После D92 (Plan 22 Ф.5) _nova_active_scope всегда non-NULL
         * в user-code; fiber без scope — это runtime bug.
         * Registry 221.1 №1988 (class): fetch the pair ONCE — the accessor is a
         * real call, and nothing can suspend between these reads. */
        NovaFiberQueue* _sc = _nova_active_scope;
        int             _sl = _nova_active_slot;
        if (!_sc || _sl < 0) {
            fprintf(stderr,
                "nova: FATAL Time.sleep called in fiber without active scope "
                "(D92 invariant violated)\n");
            abort();
        }
        /* Plan 83.11 Ф.3: route to centralized driver if started, otherwise
         * fallback to legacy per-worker path (bootstrap/single-thread mode). */
        if (nova_driver_is_started()) {
            _nova_sleep_via_driver(_sc, _sl, ms);
        } else {
            _nova_sleep_via_libuv(_sc, _sl, ms);
        }
        return NOVA_UNIT;
    } else if (_nova_active_scope) {
        /* Main flow inside a scope, NOT a fiber (`mco_running() == NULL`)
         * — the D92 Правило 6 busy-yield fallback. Plan 221.1 №108
         * (2026-07-25): since `emit_main_wrapper` now spawns main-body AS
         * A FIBER (`_nova_main_fiber_entry`), every path that used to land
         * here from top-level user code should now hit the `mco_running()`
         * branch above instead — this branch is BELIEVED structurally
         * unreachable through normal program flow post-#108 (main-body,
         * every `supervised{}` body incl. nested, every test/bench-runner
         * chunk — all execute inside the main-fiber now). NOT YET removed
         * by NO-HIT procedure: that requires a corpus-wide proof
         * (spec_tests/conformance mega-CU + flagship) that this branch
         * is never hit, which is the INTEGRATOR's authoritative gate.
         * A hit found that IS legitimate (not a bug) means: don't
         * delete, explain why here instead. */
        /* Main flow inside a scope (D92 implicit либо explicit supervised):
         * drain queue + bounded uv_run пока deadline не пройдёт.
         * Plan 22 Ф.6: вместо busy-loop'а — drain ready, потом uv_run
         * с bounded timeout до deadline. CPU idle когда нет ready fiber'ов.
         *
         * F1 reverted (2026-05-11): попытка proper close_cb state-machine
         * вызвала hang в parallel test runs (race с другими event-loop
         * activities). Откат к simple uv_close(NULL) + NOWAIT pass —
         * не R7 violation (NOWAIT не блокирует), это known acceptable
         * cleanup pattern. F1 откладывается до архитектурного refactor'а
         * main-flow через D93 idle hook (Plan 23+). */
        uint64_t start_ns = uv_hrtime();
        while (_nova_sleep_remaining_ms(start_ns, (uint64_t)ms)) {
            int alive = nova_supervised_step(_nova_active_scope);
            if (alive == 0) {
                /* Никого нет — просто ждём оставшееся время через
                 * uv_run UV_RUN_ONCE с pending timer на остаток. */
                uint64_t remaining = _nova_sleep_remaining_ms(start_ns, (uint64_t)ms);
                if (remaining > 0) {
                    uv_timer_t main_wait;
                    uv_timer_init(nova_current_loop(), &main_wait);
                    nova_timer_start_rel(&main_wait, _nova_main_wait_timer_cb,
                                         (uint64_t)remaining);
                    uv_run(nova_current_loop(), UV_RUN_ONCE);
                    uv_timer_stop(&main_wait);
                    uv_close((uv_handle_t*)&main_wait, NULL);
                    /* close handle через NOWAIT pass. */
                    uv_run(nova_current_loop(), UV_RUN_NOWAIT);
                }
            } else {
                /* Есть alive fiber'ы — может быть parked. */
                int parked = nova_sched_count_parked(_nova_active_scope);
                if (parked > 0 && parked == alive) {
                    /* Все parked — ждать libuv event. */
                    uint64_t remaining = _nova_sleep_remaining_ms(start_ns, (uint64_t)ms);
                    if (remaining > 0) {
                        uv_run(nova_current_loop(), UV_RUN_ONCE);
                    }
                }
            }
        }
    } else {
        /* Plan 22 Ф.6: top-level вне any scope. После D92 emit_main
         * всегда устанавливает implicit main-scope, эта ветка
         * unreachable в normal flow. Если попали сюда — runtime bug
         * (например Time.sleep в C-static initializer до main). */
        fprintf(stderr,
            "nova: FATAL Time.sleep called outside any scope — D92 "
            "invariant violated. _nova_active_scope == NULL in user-code.\n");
        abort();
    }
    return NOVA_UNIT;
}

/* Plan 175 Ф.2-v3 (снос рукописного Time-dispatch): хенд-written
 * диспатчи `Nova_Time_sleep`/`_now_unix_ms`/`_now_ms`/`_now_ns`/`_now_monotonic_ns`/
 * `_local_offset_sec` (+ `_nova_time_default_now` / `_nova_time_ensure_default`),
 * ранее жившие ЗДЕСЬ, СНЕСЕНЫ — `emit_effect_type` (emit_c.rs, ТОТ ЖЕ
 * общий путь, что у любого пользовательского `type X effect {...}`)
 * теперь генерирует `Nova_Time_<op>()` постранично из схемы
 * std/prelude/effects.nv `Time`, включая lazy `#default_handler` install-once проверку
 * инлайн в теле каждого диспатчера.
 *
 * `time_sleep_ms` выше ОСТАЁТСЯ — это тонкий `extern "C"`
 * sleep-ПРИМИТИВ (scheduler-aware: fiber-park / drain / bootstrap-block),
 * вызываемый из ВСЕГДА-присутствующего `.nv` default handler'a
 * (std/prelude/effects.nv `time_default`) точно так же, как `time_wall_unix_ms`/
 * `time_monotonic_ns`/`time_local_offset_sec` (декларированы как `extern "C" fn`
 * дальше по файлу). С-fallback больше НЕТ — ambient-поведение
 * (Time без `with`/импорта) даёт `time_default` из prelude (auto-import в
 * КАЖДЫЙ CU), не второй хардкод-слой диспатча. */

/* ──────────────────────────────────────────────────────────────────
 * Plan 173 Ф.5 п.6: nova_runtime_reset() — сброс thread-local
 * error/handler-состояния МЕЖДУ panic-тестами в одном процессе.
 * ──────────────────────────────────────────────────────────────────
 *
 * Re-entry hazard (инфра для Ф.6 panics-клаузулы): пойманная через
 * test-frame паника выходит longjmp'ом МИМО эпилогов with-блоков и
 * fail-frame pop'ов — после неё висят: устаревшие `_nova_fail_top`
 * кадры (stack-адреса уже разрушены — следующий throw = segfault),
 * `_nova_interrupt_top`, `_nova_current_handler_iframe`,
 * `_nova_last_error.live`, установленные handler-vtable слоты
 * (string/any Fail, Time, user-effects), finalizer-stack и
 * active-scope маркеры. N паник подряд в одном процессе без сброса =
 * UB со второй.
 *
 * Вызывается ТОЛЬКО codegen'ом test-runner'а между тест-фреймами
 * (Ф.6; D348). Из user-кода НЕ доступен: идентификатор не существует
 * в Nova-неймспейсе (нет decl в std) — ссылка = compile error;
 * см. neg-тест err173/neg/f5_runtime_reset_unavailable.
 *
 * Handler-слоты сбрасываются через per-thread effect-registry (все
 * зарегистрированные TLS-адреса — built-in + user effects): дефолт
 * каждого слота = NULL (fallback-семантика effects.h). */
static inline void nova_runtime_reset(void) {
    _nova_fail_top = NULL;
    _nova_interrupt_top = NULL;
    _nova_current_handler_iframe = NULL;
    _nova_last_error.live = 0;
    nova_throw_trace_reset();       /* [M-173-error-return-trace] */
    _nova_throw_site.file = NULL;   /* стейл throw-site не течёт в следующий тест */
    _nova_handler_Fail = NULL;
    _nova_handler_Fail_any = NULL;
    _nova_handler_Time = NULL;
    _nova_active_finalizer_stack = NULL;
    _nova_active_scope = NULL;
    _nova_active_slot = -1;
    for (int i = 0; i < _nova_effect_registry.count; i++) {
        *_nova_effect_registry.slots[i] = NULL;
    }
}

#endif /* NOVA_RT_FIBERS_H */







