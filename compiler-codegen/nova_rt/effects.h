#ifndef NOVA_RT_EFFECTS_H
#define NOVA_RT_EFFECTS_H

#include "env_read.h"
#include "nova_rt.h"
#include <setjmp.h>
#if defined(_WIN32)
#  include <stdlib.h>   /* _exit (nova_process_exit_now) */
#else
#  include <unistd.h>   /* _exit (nova_process_exit_now) */
#endif

/* ---- Fail effect — setjmp/longjmp based ---- *
 *
 * Nova `?` operator propagates a Fail upward.
 * Implementation: each `with Fail` (or function with Fail in signature)
 * pushes a jmp_buf onto a thread-local stack. `?` does longjmp to the
 * nearest handler.
 *
 * Generated code pattern for  fn f() Fail -> T:
 *
 *   NovaFailFrame _frame;
 *   nova_fail_push(&_frame);
 *   if (setjmp(_frame.jmp) != 0) {
 *       nova_fail_pop();
 *       return nova_fail_propagate();  // re-throw upward
 *   }
 *   ... body ...
 *   nova_fail_pop();
 */

/* Plan 49 Ф.0: kinded throws — у throw'а есть «вид», переживающий longjmp.
 * USER = обычная пользовательская ошибка (throw, ?, !!, assert);
 * CANCEL = кооперативная отмена scope'а — не «убегает» наружу.
 * См. supervised_run + emit_with kind-aware dispatch (Ф.3). */
typedef enum {
    NOVA_THROW_USER       = 0,
    NOVA_THROW_CANCEL     = 1,
    NOVA_THROW_USER_TYPED = 2,  /* Plan 61 Ф.2: typed user throw payload */
    NOVA_THROW_PANIC      = 3,  /* Plan 110.1.4.g (D188): panic distinct
                                   из throw для ConsumeScope outcome
                                   discrimination (Panic vs Failure variant). */
} NovaThrowKind;

/* Plan 100.4.1 (D158): Suppressed-chain node для multi-error composition.
 * Cleanup-fail во время propagation НЕ заменяет primary error — он
 * appended в chain'е. Caller инспектирует через MultiError API
 * (.suppressed() returns chain в order firing). LIFO для multi-defer'ов.
 *
 * Storage: GC-managed (nova_alloc). Chain owned by NovaFailFrame's
 * error_suppressed head pointer; на frame pop chain переноситcя в
 * outer frame через nova_rethrow_with_suppressed. */
typedef struct NovaErrorChain {
    nova_str               msg;
    NovaThrowKind          kind;
    void*                  user_payload;
    NovaTypeId             user_type_id;
    struct NovaErrorChain* next;
    uintptr_t              message_identity;
} NovaErrorChain;

typedef struct NovaFailFrame {
    jmp_buf            jmp;
    nova_str           error_msg;
    NovaThrowKind      error_kind;
    void*              error_reason_ptr;   /* Plan 49 typed cancel */
    void*              error_user_payload; /* Plan 61 Ф.2 typed user payload */
    NovaTypeId         error_user_type_id; /* Plan 61 Ф.2 NovaTypeId of payload */
    NovaErrorChain*    error_suppressed;   /* Plan 100.4.1 D158 — head of suppressed chain (NULL = no chain) */
    /* Plan 173 Ф.4 #6 (D158 model B): 1 = per-cleanup frame wrapped around a
     * defer/consume-cleanup body running while ANOTHER error is unwinding
     * (FAIL / interrupt exit-paths). While the NEAREST frame is a cleanup
     * frame, throw dispatchers SKIP handler dispatch (Nova_Fail_fail /
     * nova_throw_typed / generated per-E entries) — a failing cleanup must
     * compose into the suppressed pocket, NOT hijack the scope's own
     * with-Fail handler (which would misfire a typed arm on a foreign payload
     * and overwrite the in-flight result). An explicit handler-wrap INSIDE
     * the cleanup body pushes its own non-cleanup frame → dispatch works
     * (D158 backward-compat silent-suppress idiom preserved). Normal-exit
     * cleanup frames are NOT marked (their failure = primary; handler fires). */
    int                is_cleanup;
    /* #680: 1 while THIS frame's own handler arm is running. A throw from
     * that arm must not land here -- this frame's landing pad means "the
     * body's error was handled", and the arm's error is not the body's.
     * `nova_fail_landing()` skips shielded frames. Reads and writes still go
     * through `_nova_fail_top` unchanged: the arm's payload is stamped into
     * and read out of this very frame. */
    struct NovaFailFrame* prev;
    /* TAIL, deliberately: putting it before `prev` moved every later offset,
     * and the prebuilt nova_rt archive still had the old layout -- the two
     * disagreed about where `prev` and `jmp` live. Additive-at-the-end is the
     * same discipline the vtables use (#693(2)). */
    int arm_shield;
    /* Registry 221.1 №2065 (D65 rule 2): the error type THIS frame's `with
     * Fail[E]` handles, NOVA_TID_NONE for every other frame and for a
     * catch-all `with Fail`. A throw of another type lands here on its way
     * out (the dispatcher runs the MATCHING arm, wherever on the stack it is,
     * then unwinds to the nearest frame); `nova_scope_exit` reads this to
     * tell "my handler ran" from "a foreign error is passing through".
     * Zeroed by nova_fail_push, set by codegen right after it. Tail field:
     * additive at the end, see the note above. */
    NovaTypeId fail_tid;
    /* №2065: set by the dispatcher when THIS frame's own arm is invoked.
       Its landing pad can be reached with no error stamped in the frame at
       all -- a `with Fail[T]` whose arm ran in the fiber of the failing
       operation (D441 §3) completes its owner through that pad -- and then
       the type comparison below has nothing to compare. `nova_scope_exit`
       reads it. Zeroed by nova_fail_push. */
    int fail_arm_ran;
    int dispatch_boundary; /* Finish a decision or leave a timed body before dispatching to an outer Fail. */
    /* D517. Volatile because a failed initializer crosses setjmp.
     * The callback keeps standalone effect-only consumers independent
     * of the scheduler. Successful construction removes its own guard. */
    volatile size_t pending_pins;
    void (*volatile rollback_pin)(void);
} NovaFailFrame;

/* Registry 221.1 №2065 (D65 rule 2): defined with the handler stack, below
 * (`nova_fail_lookup`); declared here for `nova_scope_exit`. */
static inline int nova_fail_frame_accepts(const NovaFailFrame* f);

/* [221.1 №431 остаток — окно p431b] FIBER-EXIT ANCHOR.
 *
 * A fiber cannot end itself from the middle of its body: `mco_yield` only
 * SUSPENDS it (the scheduler keeps resuming a merely-yielded coroutine —
 * that is the silent CPU-hang the p431 window measured and rejected), and
 * a coroutine dies ONLY by returning from its entry function. So "retire
 * exactly this fiber and let the program live" needs a return point
 * established AT FIBER ENTRY that any point inside the body can jump to.
 * That is this anchor: a `jmp_buf` living in the entry function's own
 * frame (the outermost frame of the fiber's own stack — longjmp to it is
 * an ordinary same-stack unwind, never a cross-coroutine jump), reached
 * through a pointer parked in the fiber's `NovaSpawnCtxBase`
 * (`_nova_fiber_anchor`, fibers.h) rather than in a TLS slot.
 *
 * Why the ctx and not TLS: the whole failure this mechanism exists for is
 * `_nova_fail_top == NULL` — a TLS slot that the scheduler's per-fiber
 * save/restore dance can legitimately be mid-swap on. The ctx pointer is
 * reached from `mco_get_user_data(mco_running())`, i.e. from the running
 * coroutine itself, and is therefore immune to exactly that race.
 *
 * Armed by every codegen fiber-entry function (emit_spawn,
 * emit_parfor_drain_fiber, emit_detach) as its FIRST act — before even
 * the prologue safepoint, which can itself throw a cancel while the
 * fiber's root fail-frame is not yet pushed — and disarmed right before
 * the entry's epilogue, so a late cancel arriving DURING the epilogue
 * cannot jump back into an already-finished body. */
typedef struct NovaFiberAnchor {
    jmp_buf jmp;
} NovaFiberAnchor;

/* Thread-local fail stack */
#ifdef _MSC_VER
__declspec(thread) extern NovaFailFrame* _nova_fail_top_tls;
#else
extern __thread NovaFailFrame* _nova_fail_top_tls;
#endif
/* Registry 221.1 №1988 (class): every fiber-scoped TLS slot is re-read on the
 * current thread through a noinline accessor. The fiber may be resumed on
 * another worker; a cached address of the old thread's slot would point at
 * empty/foreign state (see nova_rt.h, "Effect-handler TLS slots"). */
static inline NOVA_NOINLINE NovaFailFrame** nova_fail_top_slot(void) {
    NOVA_SLOT_BARRIER();
    return &_nova_fail_top_tls;
}
#define _nova_fail_top (*nova_fail_top_slot())

static inline void nova_fail_push(NovaFailFrame* f) {
    f->pending_pins = 0;
    f->rollback_pin = NULL;
    f->is_cleanup = 0;  /* Plan 173 Ф.4 #6: default; codegen marks cleanup frames */
    /* 173.4 Ф.2(а): ЦЕПОЧКА ОБЯЗАНА НАЧИНАТЬСЯ ПУСТОЙ. Кадр приходит со стека
     * (кодоген эмитит голое `NovaFailFrame _ff;`), а читатели поля появились:
     * сайт отчёта файбера передаёт `_ff.error_suppressed` наружу. Без этой
     * строки туда уехал бы мусор со стека, по которому nv_compose_suppressed
     * пошёл бы гулять — краш на пути ошибки, то есть самом непроверяемом. */
    f->error_suppressed = NULL;
    f->arm_shield = 0;  /* #680: stack-allocated frame, must not inherit garbage */
    f->fail_tid = NOVA_TID_NONE;  /* №2065: same reason -- accept-all until codegen says otherwise */
    f->dispatch_boundary = 0;
    f->fail_arm_ran = 0;          /* №2065: same reason -- no arm ran for this frame yet */
    f->prev = _nova_fail_top;
    _nova_fail_top = f;
}


/* #680: where a throw should land.
 *
 * Ordinarily the nearest frame, i.e. `_nova_fail_top`. While a handler arm is
 * running, the frame that installed that arm is shielded and skipped: its
 * landing pad means "the body's error was handled", which is a false answer to
 * an error the ARM raised. Skipping it makes the arm's throw an unhandled error
 * with a real report, which is what it is.
 *
 * With nothing shielded this is exactly `_nova_fail_top`, so every other path
 * behaves as before.
 */
static inline NovaFailFrame* nova_fail_landing(void) {
    NovaFailFrame* f = _nova_fail_top;
    /* Kill-switch: pre-fix behaviour on the same binary, for the both-ways
     * proof the fixtures need. */
    if (nova_env_present("NOVA_KILL_ARM_SHIELD")) {
        return f;
    }
    while (f && f->arm_shield) {
        f = f->prev;
    }
    return f;
}

/* Plan 173 Ф.4 #6 (D158 model B): true while the nearest fail-frame is a
 * per-cleanup frame (unwind in progress) — throw dispatchers bypass handler
 * dispatch so the cleanup failure lands in that frame and composes into the
 * suppressed pocket instead of hijacking the scope's handler. */
static inline int nova_in_cleanup_unwind(void) {
    return _nova_fail_top && _nova_fail_top->is_cleanup;
}

static inline void nova_fail_pop(void) {
    NovaFailFrame *f = _nova_fail_top;
    if (!f) return;
    _nova_fail_top = f->prev;
    while (f->pending_pins) {
        --f->pending_pins;
        f->rollback_pin();
    }
}

/* #680: the jump half of `nova_fail_landing()`, which stays a pure lookup.
 *
 * `land` may lie further out than `_nova_fail_top` because the frames between
 * run their own handler arm and are shielded. Their owners' epilogues are
 * jumped over by the longjmp, so this is the only place that takes them off
 * the chain -- and it must do so BEFORE the jump: here their storage is still
 * live (the throw is a callee of theirs), so `nova_fail_pop()` reads real
 * `pending_pins` and runs the real D517 rollback. Left on the chain, the
 * landing frame's own `nova_fail_pop()` popped a dead frame instead and read
 * those fields out of storage the throw had already reused.
 *
 * With nothing skipped this is the plain longjmp, as before. */
static inline void nova_fail_jump(NovaFailFrame* land) {
    while (_nova_fail_top && _nova_fail_top != land) {
        nova_fail_pop();
    }
    longjmp(land->jmp, 1);
}

/* ──────────────────────────────────────────────────────────────────
 * Plan 173 Ф.4 #5 (D188/D190): STABLE error snapshot (type only —
 * storage moved per-fiber by Plan 201 trace-per-fiber, see combined
 * `NovaFiberErrorState` below).
 * ──────────────────────────────────────────────────────────────────
 *
 * The per-throw error identity (msg/kind/typed-payload/tid) lives on a
 * `NovaFailFrame` that is a STACK local of the throwing function. When a
 * `with Fail = … interrupt` handler catches a throw, control unwinds via the
 * interrupt stack, which does NOT pop fail-frames — so `_nova_fail_top` may
 * still point at a frame whose stack storage the unwind already destroyed
 * (reading it segfaults once the throw came from a nested function).
 *
 * `_nova_last_error` snapshots those four stable, self-owned fields (the typed
 * payload is heap/GC-boxed at the throw site and outlives the stack frame; the
 * msg is a heap/static `nova_str`) at throw-time, so a defer/consume-cleanup
 * unwound via `interrupt` can recover the ORIGINAL typed error for
 * `Failure(any)` → `if err is T`. `.live` gates the read: set on every
 * throw/panic, cleared when the error is caught (nova_scope_exit CATCH) —
 * a pure value-`interrupt` with no in-flight throw sees `.live == 0` and
 * falls back to the plain `"interrupt"` marker. */
typedef struct {
    int           live;   /* 1 while an error is propagating; 0 once caught */
    NovaFailFrame frame;  /* stable snapshot of the in-flight error */
} NovaLastError;

/* ──────────────────────────────────────────────────────────────────
 * Plan 173 Ф.5 п.7 (Zig-парность, минимум): throw-site трассировка
 * (type only — storage moved per-fiber below, Plan 201).
 * ──────────────────────────────────────────────────────────────────
 *
 * Codegen стемпит `nova_throw_site_set("file.nv", line)` НЕПОСРЕДСТВЕННО
 * перед каждым user-`throw`/`panic()`/`unreachable()` (только на
 * error-path — happy-path не затронут). Все uncaught-abort-ветки
 * (unhandled Fail / composite / typed / panic) печатают
 * `  at <file>:<line> (throw site)` вслед за сообщением — debug-парность
 * Zig error-return-trace минимум (полный propagation-trace —
 * `[M-173-error-return-trace]`). assert/contract уже location-first
 * (D13 amend) — их не стемпим. */
typedef struct {
    const char* file;  /* NULL = сайт неизвестен (runtime-internal throw) */
    int         line;
} NovaThrowSite;

/* ──────────────────────────────────────────────────────────────────
 * [M-173-error-return-trace] (Plan 173 хвост, 2026-07-13): ПОЛНЫЙ
 * propagation-trace — ring-buffer rethrow-точек цепочки `?`-проброса
 * (Zig error-return-trace парность) поверх throw-site минимума Ф.5 п.7
 * (type only — storage moved per-fiber below, Plan 201).
 * ──────────────────────────────────────────────────────────────────
 *
 * Codegen стемпит `nova_throw_trace_push("file.nv", line)` на КАЖДОЙ
 * `?`-точке проброса ошибки (Result-Err early-return и Fail-context
 * конверсия Err→throw) — только на error-path, happy-path не затронут.
 * Ring фиксированной ёмкости: при переполнении старейшие записи
 * перезаписываются (хвост цепочки — самые информативные кадры ближе
 * к границе); `count` хранит суммарное число push'ей для диагностики
 * «N ранних кадров вытеснено».
 *
 * Сброс (= трасса принадлежит ОДНОЙ in-flight ошибке):
 *   - fresh throw-origin — nova_throw_site_set (codegen стемпит его
 *     перед каждым user-throw/panic/unreachable);
 *   - ошибка поймана/поглощена — nova_scope_exit CATCH,
 *     interrupt-consume (effects.c), nova_runtime_reset (fibers.h).
 * Err(...)-конструктор БЕЗ throw трассу не сбрасывает (нет стемпа) —
 * задокументированное ограничение: две подряд Result-mode ошибки,
 * первая из которых разобрана match'ем, могут оставить свои кадры
 * в хвосте следующего дампа. */
#define NOVA_THROW_TRACE_CAP 16

typedef struct {
    NovaThrowSite entries[NOVA_THROW_TRACE_CAP];
    int           count;  /* всего push'ей с последнего reset */
} NovaThrowTrace;

/* ──────────────────────────────────────────────────────────────────
 * Plan 201 «trace-per-fiber» (2026-07-13): combined per-owner bucket +
 * ONE pointer swapped per-fiber around mco_resume.
 * ──────────────────────────────────────────────────────────────────
 *
 * Bug this fixes (docs/plans/173-tails-progress.md §201.3): `_nova_last_
 * error` / `_nova_throw_site` / `_nova_throw_trace` used to be plain
 * `__thread` globals — pure OS-thread-local, NOT part of the per-fiber
 * save/restore set (`_nova_fail_top`/`_nova_interrupt_top`/handler-
 * snapshot) that runtime.c swaps around every `mco_resume` (Plan 44.5
 * Layer 5). Work-stealing (`nova_runq_steal`) and parking mid-unwind in
 * a defer/cleanup body (`nova_sched_park_until` — real path: Net-cleanup
 * closing a socket inside `errdefer`) let a fiber's throw-trace be
 * overwritten by whichever OTHER fiber happens to run on the same OS
 * thread while the first is parked — the propagation-trace in an
 * uncaught-abort dump comes out mixed/truncated. Catch mechanics
 * (`_nova_fail_top` longjmp chain) were never affected — this was a
 * diagnostics-only bug.
 *
 * Fix: bundle all three into one `NovaFiberErrorState` and give each
 * fiber its OWN persistent bucket — embedded in its home `NovaFiberQueue`
 * slot arrays (fibers.h `fiber_error_state[]`, allocated once when the
 * slot is created: `nova_scope_alloc_slot` for M:N-worker fibers,
 * `nova_fiber_spawn_into` for single-thread/bootstrap fibers — mirrors
 * the existing `fiber_effect_snapshot[]` array). Exactly ONE thread-local
 * pointer, `_nova_error_state_p`, is repointed at that bucket around each
 * `mco_resume` (runtime.c both worker sites + fibers.h
 * `nova_supervised_step` for the single-thread path) — same shape as the
 * existing `_nova_fail_top`/`_nova_interrupt_top` swap, so a stolen fiber
 * carries its own trace with it regardless of which OS thread resumes it.
 *
 * Chosen over copying the struct (~340 bytes, ring buffer dominates) on
 * every resume: nothing here needs value-copy semantics — a fiber's
 * bucket is fixed for its whole lifetime (ordinary throw/catch code never
 * reassigns the pointer, only the resume/restore wrapper and the one-time
 * slot-creation hook do), so pointing at it directly is both cheaper
 * (one pointer store, vs `NOVA_THROW_TRACE_CAP`×16 bytes each way) AND
 * simpler than restore-then-save-back. `_nova_last_error`/`_nova_throw_
 * site`/`_nova_throw_trace` are kept as macros over the active bucket
 * (`nova_error_state_active()`) so every existing consumer — effects.c,
 * codegen `emit_c.rs` (`_nova_last_error.frame...`, `nova_failframe_
 * suppressed_*`) — compiles unchanged; only the storage moved. */
typedef struct {
    NovaThrowKind kind;
    const void* boxed_any;
} NovaSupervisorFailureView;

typedef struct {
    NovaLastError  last_error;
    NovaThrowSite  throw_site;
    NovaThrowTrace throw_trace;
    NovaSupervisorFailureView supervisor_failure;
} NovaFiberErrorState;

#ifdef _MSC_VER
__declspec(thread) extern NovaFiberErrorState  _nova_error_state_native;
__declspec(thread) extern NovaFiberErrorState* _nova_error_state_p_tls;
#else
extern __thread NovaFiberErrorState  _nova_error_state_native;
extern __thread NovaFiberErrorState* _nova_error_state_p_tls;
#endif
/* Registry 221.1 №1988 (class): fiber-scoped slot, re-read per access. */
static inline NOVA_NOINLINE NovaFiberErrorState** nova_error_state_p_slot(void) {
    NOVA_SLOT_BARRIER();
    return &_nova_error_state_p_tls;
}
#define _nova_error_state_p (*nova_error_state_p_slot())

/* Self-healing accessor — guarantees a non-NULL bucket regardless of
 * thread-startup ordering. `_nova_error_state_p` starts NULL on a fresh
 * OS thread (zero-initialized `__thread`/`__declspec(thread)` storage);
 * this lazily points it at the thread's own `_nova_error_state_native`
 * bucket the first time anything touches error-state OUTSIDE a fiber
 * (main flow before any scope, idle worker between fibers, test-runner
 * harness) — the same role the old bare `__thread` structs played, one
 * indirection removed. Deliberately NOT a static initializer taking the
 * address of another TLS object (`= &_nova_error_state_native`): that is
 * not portably a constant expression for `__declspec(thread)` under
 * MSVC, so it is assigned here as ordinary runtime code instead.
 * runtime.c's per-fiber swap bypasses this getter and assigns
 * `_nova_error_state_p` directly to the fiber's own bucket — this getter
 * only matters for the "never touched on this thread yet" default. */
static inline NovaFiberErrorState* nova_error_state_active(void) {
    if (!_nova_error_state_p) _nova_error_state_p = &_nova_error_state_native;
    return _nova_error_state_p;
}

/* The selected child is visible only during Supervisor.on_child_fail.
 * A nested callback saves and restores this view independently of last_error. */
static inline NovaSupervisorFailureView nova_supervisor_failure_active(void) {
    return nova_error_state_active()->supervisor_failure;
}

static inline NovaSupervisorFailureView nova_supervisor_failure_swap(NovaSupervisorFailureView next) {
    NovaFiberErrorState* state = nova_error_state_active();
    NovaSupervisorFailureView previous = state->supervisor_failure;
    state->supervisor_failure = next;
    return previous;
}

#define _nova_last_error   (nova_error_state_active()->last_error)
#define _nova_throw_site   (nova_error_state_active()->throw_site)
#define _nova_throw_trace  (nova_error_state_active()->throw_trace)

/* ── Plan 173 хвост (D414 §1 ← Ф.4), рефактор Plan 201 ──
 * scope MultiError-агрегация: суффикс-цепочка suppressed-ошибок
 * ПЕРЕДАЁТСЯ явным параметром (`nova_last_error_set_ex`), не через
 * ambient thread-local staging-слот (был `_nova_pending_suppressed`,
 * удалён — держался на недокументированной механикой инварианте «нет
 * точки планирования между постановкой и потреблением»; владелец
 * потребовал механику вместо комментария-инварианта). Единственный
 * caller, которому есть что передать помимо NULL — `nova_rethrow_scope`
 * (fibers.h) на хвосте `nova_supervised_run_impl`. Все прочие throw-сайты
 * не несут suppressed-цепочку и используют `nova_last_error_set`
 * (обёртку с suppressed=NULL — прежнее поведение, D158: новая ошибка =
 * новый карман). */
static inline void nova_last_error_set_ex(nova_str msg, NovaThrowKind kind,
                                          void* payload, NovaTypeId tid,
                                          NovaErrorChain* suppressed) {
    _nova_last_error.live               = 1;
    _nova_last_error.frame.error_msg           = msg;
    _nova_last_error.frame.error_kind          = kind;
    _nova_last_error.frame.error_reason_ptr    = NULL;
    _nova_last_error.frame.error_user_payload  = payload;
    _nova_last_error.frame.error_user_type_id  = tid;
    _nova_last_error.frame.error_suppressed    = suppressed;
}

static inline void nova_last_error_set(nova_str msg, NovaThrowKind kind,
                                       void* payload, NovaTypeId tid) {
    nova_last_error_set_ex(msg, kind, payload, tid, NULL);
}

/* ── Plan 201 Ф.2: debug tripwire — класс «ambient TLS staging слот, чья
 * корректность держится на инварианте "нет точки планирования между
 * постановкой и потреблением"» ────────────────────────────────────────
 *
 * Единственный известный представитель этого класса — `_nova_pending_
 * suppressed` (D414 §1) — удалён выше (см. comment над
 * `nova_last_error_set_ex`): цепочка теперь идёт explicit-параметром
 * через `nova_rethrow_scope` (fibers.h), так что производителю/потребителю
 * структурно нечего терять на scheduling-точке между ними.
 *
 * Этот tripwire — ЗАПРЕТ НА БУДУЩЕЕ, а не диагностика текущего дефекта:
 * реестр проверок пуст, потому что живых слотов этого класса нет. Если
 * когда-нибудь появится НОВЫЙ ambient-слот с тем же контрактом
 * (producer ставит значение "на потом", consumer читает его позже БЕЗ
 * явной параметр-передачи, а между ними возможен park/yield/channel/
 * sleep/IO) — он обязан либо (предпочтительно) стать explicit-параметром
 * по образцу выше, либо добавить сюда РЕАЛЬНУЮ проверку "слот невзведён"
 * вместо комментария-инварианта (то, что владелец потребовал для
 * _nova_pending_suppressed). Другие живые TLS-слоты (`_nova_fail_top`,
 * `_nova_interrupt_top`, handler-vtable-слоты, `_nova_active_scope`) —
 * НЕ этого класса: они намеренно переживают scheduling-точки как per-
 * fiber динамический контекст и явно save/restore'ятся вокруг
 * mco_resume (runtime.c, Plan 44.5 Layer 5) — их корректность держится
 * на этом save/restore коде, не на "не должно планироваться".
 *
 * Plan 201 «trace-per-fiber» (2026-07-13): `_nova_last_error`/
 * `_nova_throw_site`/`_nova_throw_trace` (через `_nova_error_state_p`,
 * см. `NovaFiberErrorState` выше) ПЕРЕЕХАЛИ в тот же save/restore класс,
 * что и `_nova_fail_top`/`_nova_interrupt_top`. До переезда они были
 * плоскими `__thread`-глобалями БЕЗ per-fiber изоляции вообще — не
 * представителем ЭТОГО tripwire-класса (не держались на инварианте
 * «нет точки планирования между постановкой и потреблением», их
 * баг был проще: полное отсутствие per-fiber save/restore), а
 * самостоятельным диагностическим дефектом (docs/plans/173-tails-
 * progress.md §201.3: work-stealing + park-в-defer смешивали trace
 * между fiber'ами). Теперь их корректность тоже держится на явном
 * save/restore вокруг mco_resume (runtime.c) и nova_supervised_step
 * (fibers.h) — они ambient уже НЕ являются ни в каком смысле.
 *
 * Вызывается из `nova_gopark` (nova_sched.h) — единственной настоящей
 * точки, где живой fiber передаёт управление планировщику (mco_yield).
 * Debug-only (см. R2-tripwire конвенцию, fibers.h): no-op под NDEBUG. */
static inline void nova_assert_no_ambient_error_staging(void) {
    /* Реестр пуст — см. doc-comment выше. */
}

#if !defined(NDEBUG)
#  define NOVA_ASSERT_NO_AMBIENT_ERROR_STAGING() nova_assert_no_ambient_error_staging()
#else
#  define NOVA_ASSERT_NO_AMBIENT_ERROR_STAGING() ((void)0)
#endif

static inline const char* nova_loc_cstr(nova_str s, char* buf, size_t cap);

/* Plan 280 E3-b (D468): storage for a location that arrives as a `nova_str`.
 *
 * The contract and assert doors could take a stack buffer because they copy
 * the name into their own message immediately. These doors CANNOT: they STORE
 * the pointer (`e->file = file` below, and `_nova_throw_site.file`), and it is
 * read later, when the panic is rendered. A `CallerLoc` produced by
 * `caller_loc()` points at an interned static and would be safe, but a
 * hand-built `CallerLoc { file: <slice>, line: n }` is not, so the string has
 * to be owned here.
 *
 * SIZE IS DERIVED, NOT PICKED. At most NOVA_THROW_TRACE_CAP (16) trace entries
 * plus the one dominant site are live at any moment -- 17. The pool rotates,
 * so slot k is reused after NOVA_LOC_POOL_CAP more interns; with 24 > 17 the
 * entry that owned it has already been overwritten in the 16-ring by then, so
 * no live pointer is ever clobbered. Literal call sites do not consume slots
 * at all: only the CallerLoc path interns.
 *
 * Truncation over overflow, like every other location buffer here. */
#define NOVA_LOC_POOL_CAP 24
#define NOVA_LOC_POOL_LEN 260
/* [221.1 №TBD, class "mutable static in a header-only runtime"] defined in
 * runtime.c, extern here: under the multi-TU split every part would own a
 * private pool, and a location interned in one part (pointer stored into a
 * throw site) would rotate independently of the copies other parts read. */
extern char _nova_loc_pool[NOVA_LOC_POOL_CAP][NOVA_LOC_POOL_LEN];
extern int  _nova_loc_pool_next;

static inline const char* nova_loc_intern(nova_str s) {
    char* slot = _nova_loc_pool[_nova_loc_pool_next % NOVA_LOC_POOL_CAP];
    _nova_loc_pool_next++;
    return nova_loc_cstr(s, slot, NOVA_LOC_POOL_LEN);
}

static inline void nova_throw_trace_reset(void) {
    _nova_throw_trace.count = 0;
}

static inline void nova_throw_trace_push(const char* file, int line) {
    NovaThrowSite* e =
        &_nova_throw_trace.entries[_nova_throw_trace.count % NOVA_THROW_TRACE_CAP];
    e->file = file;
    e->line = line;
    _nova_throw_trace.count++;
}

/* 173.4 Ф.2(б) (реестр №445): бросок ВО ВРЕМЯ РАЗМОТКИ cleanup — это
 * ПОДАВЛЕННАЯ ошибка (D158 model B), а не новая первопричина: первичная
 * продолжает лететь, а cleanup-ошибка едет в кармане. Значит она не имеет
 * права затирать throw-site первичной и обнулять её трассу.
 *
 * ЗАМЕР ДО ПОЧИНКИ (2026-08-15): `fn tx() Fail -> () { defer { throw
 * "CLEANUP" }; throw "PRIMARY" }` печатал
 *     nova: unhandled Fail: PRIMARY
 *       at tx.nv:4 (throw site)      <- строка 4 это сам defer
 * и `trace: []` — запись противоречила себе: сообщение от первичной,
 * точка броска от cleanup'а.
 *
 * Почему в РАНТАЙМЕ, а не в кодогене: тело defer пере-эмитится на
 * четырёх run-сайтах, и на Success-копиях бросок из cleanup И ЕСТЬ
 * первопричина — его site штамповать надо (там кадр не is_cleanup, и ворота
 * пропускают); кроме того, бросок часто не лежит в теле лексически
 * (`defer { helper() }`) — только рантайм в момент броска видит размотку.
 *
 * Предикат берётся БЛИЖНИЙ и намеренно не обходит цепочку `->prev`:
 * при interrupt-размотке fail-кадры не снимаются, и дальние звенья могут
 * указывать на уже разрушенное стековое хранилище (см. шапку про interrupt
 * выше) — обход превратил бы диагностический дефект в segfault.
 * [INV-GUARD: check-panic-report-contract.sh] */
static inline void nova_throw_site_set(const char* file, int line) {
    if (nova_in_cleanup_unwind()) return;
    _nova_throw_site.file = file;
    _nova_throw_site.line = line;
    nova_throw_trace_reset();  /* [M-173-error-return-trace]: новая ошибка = новая трасса */
}

/* ДОМИНИРУЮЩИЙ штамп — для паники. Паника во время размотки НЕ
 * подавляется: по nova_scope_exit она перебрасывается и становится первичной
 * (D13: panic не деградирует до ловимого USER). Значит и site обязан стать её:
 * если ворота поставить без этого входа, сообщение будет от паники, а точка
 * броска от первичной — то же самопротиворечие, переехавшее на шаг. */
static inline void nova_throw_site_set_dominant(const char* file, int line) {
    _nova_throw_site.file = file;
    _nova_throw_site.line = line;
    nova_throw_trace_reset();
}

/* [M-173-error-return-trace]: обновить throw-site БЕЗ сброса трассы —
 * для конверсии УЖЕ пропагирующей Result-ошибки в Fail-эффект (`!!` на
 * Err): бросок здесь — не новая ошибка, а звено той же `?`-цепочки;
 * накопленные propagation-кадры должны пережить конверсию. */
static inline void nova_throw_site_mark(const char* file, int line) {
    _nova_throw_site.file = file;
    _nova_throw_site.line = line;
}

/* Plan 280 E3-b (D468): the same three doors taking the file as a `nova_str`,
 * used when the throwing function declares a `CallerLoc` parameter. Each owns
 * its string through the pool above -- see the note there for why a stack
 * buffer is wrong here and right for the contract doors. */
static inline void nova_throw_trace_push_s(nova_str file, int line) {
    nova_throw_trace_push(nova_loc_intern(file), line);
}

static inline void nova_throw_site_set_s(nova_str file, int line) {
    nova_throw_site_set(nova_loc_intern(file), line);
}

static inline void nova_throw_site_set_dominant_s(nova_str file, int line) {
    nova_throw_site_set_dominant(nova_loc_intern(file), line);
}

static inline void nova_throw_site_mark_s(nova_str file, int line) {
    nova_throw_site_mark(nova_loc_intern(file), line);
}

/* fwd (D462): the renderer below prints the throw site via this helper. */
static inline void nova_throw_site_dump(void);

/* Печать throw-site + propagation-trace в uncaught-abort ветках
 * (обе части независимо no-op при отсутствии данных). */
/* ──────────────────────────────────────────────────────────────────
 * D462 (владелец 2026-08-15): ОДИН источник записи об отказе, ДВА рендерера.
 *
 * Данные об отказе рантайм собирал и раньше — вид (panic/throw/cancel/typed),
 * сообщение, точку броска, `?`-цепочку (_nova_throw_trace), цепочку
 * подавленных (D158). Не было КОНТРАКТА ВЫВОДА: четыре места печатали их
 * своими fprintf'ами, поэтому машине текст приходилось разбирать догадкой, а
 * novac был вынужден клеить §7-JSON руками внутрь строки паники (дверь ice()).
 *
 * Теперь печать идёт через `nova_report_emit`, а ФОРМАТ выбирает переменная
 * окружения `NOVA_PANIC_FORMAT`:
 *   не задана / `text` (ПО УМОЛЧАНИЮ) — прежний человеческий вывод, байт в байт;
 *   `json` — одна строка JSON со всеми полями записи.
 * Дефолт намеренно человеческий: инструмент просит машинный формат явно, а
 * пользователь не должен читать JSON, не попросив.
 * ────────────────────────────────────────────────────────────────── */
static inline int nova_report_json_mode(void) {
    static int cached = -1;
    if (cached < 0) {
        char v = nova_env_first("NOVA_PANIC_FORMAT");
        cached = (v == 'j') ? 1 : 0;   /* "json" */
    }
    return cached;
}

static inline const char* nova_report_kind_name(NovaThrowKind k) {
    switch (k) {
        case NOVA_THROW_CANCEL:     return "cancel";
        case NOVA_THROW_PANIC:      return "panic";
        case NOVA_THROW_USER_TYPED: return "typed";
        default:                    return "fail";
    }
}

/* JSON-строка: экранируем всё, что требует JSON.
 * [INV-GUARD: check-panic-report-contract.sh] — страж разбирает
 * выведенную запись НАСТОЯЩИМ парсером, так что пропущенное экранирование
 * падает шагом гейта, а не остаётся обещанием в комментарии. */
static inline void nova_report_json_str(FILE* out, const char* s, size_t n) {
    fputc('"', out);
    for (size_t i = 0; i < n; i++) {
        unsigned char c = (unsigned char)s[i];
        switch (c) {
            case '"':  fputs("\\\"", out); break;
            case '\\': fputs("\\\\", out); break;
            case '\n': fputs("\\n", out);  break;
            case '\r': fputs("\\r", out);  break;
            case '\t': fputs("\\t", out);  break;
            default:
                if (c < 0x20) fprintf(out, "\\u%04x", c);
                else fputc((int)c, out);
        }
    }
    fputc('"', out);
}

/* D158 stores the newest suppression at the head. Report the first
 * failure first without mutating nodes shared with the failure snapshot.
 * Only the terminal report walks backwards (bounded to 256 by D193).
 * Avoid allocation and extra stack space on a failing fiber. */
static inline const NovaErrorChain* nova_report_next_error(
        const NovaErrorChain* head, const NovaErrorChain* previous) {
    if (head == previous) return NULL;
    while (head && head->next != previous) head = head->next;
    return head;
}

/* Единая точка терминальной печати отказа.
 * `headline` — человеческая шапка прежнего вида ("panic: ", "nova: unhandled
 * Fail: " и т.д.); в JSON она не участвует — там есть поле `kind`.
 * `suppressed` — голова цепочки D158 или NULL. */
static inline void nova_report_emit(NovaThrowKind kind,
                                    const char* headline,
                                    nova_str msg,
                                    const char* type_name,
                                    NovaErrorChain* suppressed) {
    if (!nova_report_json_mode()) {
        fwrite(headline, 1, strlen(headline), stderr);
        /* D437-compat: у typed Fail имя типа payload'а стоит в скобках ПЕРЕД
         * сообщением — прежняя форма `(<Type>): <msg>`. В JSON то же самое
         * живёт отдельным полем `payload_type`. */
        if (type_name) { fputc('(', stderr); fputs(type_name, stderr); fputs("): ", stderr); }
        if (msg.len > 0) fwrite(msg.ptr, 1, msg.len, stderr);
        fwrite("\n", 1, 1, stderr);
        {
            const NovaErrorChain* c = nova_report_next_error(suppressed, NULL);
            int i = 1;
            while (c) {
                fprintf(stderr, "  suppressed [%d]: %.*s\n", i, (int)c->msg.len, c->msg.ptr);
                c = nova_report_next_error(suppressed, c); i++;
            }
        }
        nova_throw_site_dump();
        return;
    }
    /* JSON: одна строка, стабильные ключи. */
    fputs("{\"nova_failure\":1,\"kind\":", stderr);
    nova_report_json_str(stderr, nova_report_kind_name(kind), strlen(nova_report_kind_name(kind)));
    fputs(",\"message\":", stderr);
    nova_report_json_str(stderr, msg.len ? (const char*)msg.ptr : "", msg.len);
    if (type_name) {
        fputs(",\"payload_type\":", stderr);
        nova_report_json_str(stderr, type_name, strlen(type_name));
    }
    if (_nova_throw_site.file) {
        fputs(",\"site\":{\"file\":", stderr);
        nova_report_json_str(stderr, _nova_throw_site.file, strlen(_nova_throw_site.file));
        fprintf(stderr, ",\"line\":%d}", _nova_throw_site.line);
    }
    {
        int total = _nova_throw_trace.count;
        int kept  = total < NOVA_THROW_TRACE_CAP ? total : NOVA_THROW_TRACE_CAP;
        int first = total - kept;
        fputs(",\"trace\":[", stderr);
        for (int i = first; i < total; i++) {
            NovaThrowSite* e = &_nova_throw_trace.entries[i % NOVA_THROW_TRACE_CAP];
            if (i > first) fputc(',', stderr);
            fputs("{\"file\":", stderr);
            nova_report_json_str(stderr, e->file ? e->file : "", e->file ? strlen(e->file) : 0);
            fprintf(stderr, ",\"line\":%d}", e->line);
        }
        fputc(']', stderr);
        fprintf(stderr, ",\"trace_dropped\":%d", first > 0 ? first : 0);
    }
    {
        const NovaErrorChain* c = nova_report_next_error(suppressed, NULL);
        fputs(",\"suppressed\":[", stderr);
        int i = 0;
        while (c) {
            if (i > 0) fputc(',', stderr);
            nova_report_json_str(stderr, c->msg.len ? (const char*)c->msg.ptr : "", c->msg.len);
            c = nova_report_next_error(suppressed, c); i++;
        }
        fputc(']', stderr);
    }
    fputs("}\n", stderr);
}

static inline void nova_throw_site_dump(void) {
    if (_nova_throw_site.file) {
        fprintf(stderr, "  at %s:%d (throw site)\n",
                _nova_throw_site.file, _nova_throw_site.line);
    }
    if (_nova_throw_trace.count > 0) {
        int total = _nova_throw_trace.count;
        int kept  = total < NOVA_THROW_TRACE_CAP ? total : NOVA_THROW_TRACE_CAP;
        int first = total - kept;  /* хронологический индекс старейшей retained-записи */
        fprintf(stderr, "  propagation trace (`?`-chain, oldest first):\n");
        if (first > 0) {
            fprintf(stderr, "    ... (%d earlier frame%s dropped)\n",
                    first, first == 1 ? "" : "s");
        }
        for (int i = first; i < total; i++) {
            NovaThrowSite* e =
                &_nova_throw_trace.entries[i % NOVA_THROW_TRACE_CAP];
            fprintf(stderr, "    via %s:%d (?)\n", e->file, e->line);
        }
    }
}

/* Throw: store error, longjmp to nearest handler.
 * Plan 49 Ф.0: stamp kind=USER, reason=NULL (default — обычная ошибка).
 * Plan 100.4.1 (D158): reset error_suppressed chain (fresh throw НЕ несёт
 * прошлые suppressed). Chain populated runtime'ом во время defer-cleanup
 * через nv_compose_suppressed; transferred к outer frame через
 * nova_rethrow_with_suppressed. */
/* Plan 201: explicit-suppressed variant — used by `nova_rethrow_scope`
 * (fibers.h) which HAS a suppressed chain to carry (scope MultiError
 * aggregate) and needs it threaded through without an ambient TLS relay.
 * `nova_throw` (below) is the ordinary zero-suppressed call site. */

/* ─── №436: управляемый выход вместо аварии для ОШИБОК ПРОГРАММЫ ───────────
 *
 * Разделение, принятое интегратором 2026-08-07 (указание владельца: «краши мне
 * крайне не нравятся в любом виде»):
 *
 *   ОШИБКА ПРОГРАММЫ  — необработанный `Fail`, `panic(...)` пользователя.
 *       Ситуация законно фатальна: продолжать нельзя. Но это НЕ авария рантайма,
 *       а результат работы пользовательского кода, и завершаться надо как
 *       «программа сообщила об ошибке»: диагностика + управляемый выход.
 *       `abort()` здесь даёт SIGABRT/core dump на POSIX и окно «программа
 *       перестала работать» на Windows — пользователь читает это как крах
 *       рантайма, хотя рантайм отработал корректно.
 *
 *   АВАРИЯ РАНТАЙМА  — нарушен наш инвариант (состояние испорчено, «этого не
 *       может быть»). Здесь `abort()` ОСТАЁТСЯ: дамп полезен, и мы хотим
 *       отличать свой баг от ошибки пользователя.
 *
 * Код возврата 101 — как у Rust при панике: отличим от обычного `1`
 * (пользовательский `Os.exit(1)`) и от 0.
 *
 * ВАЖНО: диагностика и `fflush` уже выполнены ВЫШЕ каждого места вызова —
 * этот помощник только завершает процесс, ничего не печатая сам. */
#ifndef NOVA_PROGRAM_ERROR_EXIT_CODE
#define NOVA_PROGRAM_ERROR_EXIT_CODE 101
#endif
static inline void nova_exit_program_error(void) {
    fflush(stdout);
    fflush(stderr);
    exit(NOVA_PROGRAM_ERROR_EXIT_CODE);
}

static inline void nova_throw_ex(nova_str msg, NovaErrorChain* suppressed) {
    nova_last_error_set_ex(msg, NOVA_THROW_USER, NULL, NOVA_TID_NONE, suppressed);  /* Ф.4 #5 */
    NovaFailFrame* _nova_land680 = nova_fail_landing();  /* #680 */
    if (_nova_land680) {
        _nova_land680->error_msg = msg;
        _nova_land680->error_kind = NOVA_THROW_USER;
        _nova_land680->error_reason_ptr = NULL;
        _nova_land680->error_user_payload = NULL;
        _nova_land680->error_user_type_id = NOVA_TID_NONE;
        /* D414 §1: suppressed chain (NULL for plain throws) — carried in the
         * frame so it survives further rethrow-hops (nova_scope_exit ->
         * nova_rethrow_with_suppressed mirrors the frame). */
        _nova_land680->error_suppressed = suppressed;
        nova_fail_jump(_nova_land680);
    }
    /* No handler: abort. Plan 20 Ф.8 follow-up: flush stdout перед
     * abort'ом, чтобы defer cleanup print'ы (буферизованные) попали
     * в output. Без этого defer-cleanup print видно в exit-code, но
     * не в stdout (теряется при abort). */
    fflush(stdout);
    nova_report_emit(NOVA_THROW_USER, "nova: unhandled Fail: ", msg, NULL, suppressed);  /* D462 */
    nova_exit_program_error();  /* №436: ошибка ПРОГРАММЫ — управляемый выход, не авария */
}

static inline void nova_throw(nova_str msg) {
    nova_throw_ex(msg, NULL);
}

/* [221.1 №431] `_nova_fail_top == NULL` at a cancel-throw is NOT a reason to
 * abort() the whole process — D75 (`spec/decisions/06-concurrency.md`)
 * promises `tok.cancel()` is a harmless no-op once "the token isn't bound,
 * or the scope has already ended". All 8 call sites of
 * nova_throw_cancel(_reason) across channels.h/fibers.h share the SAME
 * shape (a fiber woke up, observed its OWN scope's cancel_requested, and
 * throws) — absence of a fail-frame at that exact moment means precisely
 * that: nobody is left to catch it. Defined in effects.c (not inline here)
 * because effects.h is included before fibers.h/minicoro.h — same reason
 * nova_in_fiber() lives there instead of here. */
void _nova_cancel_no_handler(void);

/* Plan 49 Ф.0: cancel-throw — kind=CANCEL, reason=NULL (Ф.1 заполняет
 * caller через _reason вариант). */
static inline void nova_throw_cancel(nova_str msg) {
    nova_last_error_set(msg, NOVA_THROW_CANCEL, NULL, NOVA_TID_NONE);  /* Ф.4 #5 */
    NovaFailFrame* _nova_land680 = nova_fail_landing();  /* #680 */
    if (_nova_land680) {
        _nova_land680->error_msg = msg;
        _nova_land680->error_kind = NOVA_THROW_CANCEL;
        _nova_land680->error_reason_ptr = NULL;
        _nova_land680->error_user_payload = NULL;
        _nova_land680->error_user_type_id = NOVA_TID_NONE;
        _nova_land680->error_suppressed = NULL;  /* D158 */
        nova_fail_jump(_nova_land680);
    }
    /* [221.1 №431] No handler = the addressee scope already unwound
     * (D75 no-op) — quietly retire this fiber instead of abort()ing the
     * process. See _nova_cancel_no_handler (effects.c) for the full
     * rationale and the counter/diagnostics it maintains. */
    _nova_cancel_no_handler();
}

/* Plan 49 Ф.1: cancel-throw с типизированной причиной. `reason_ptr` —
 * box'нутый `T` (caller-owned, переживает scope). Для CancelToken[str]
 * указывает на nova_str; для CancelToken[T] (Ф.6) — на box'нутый T. */
static inline void nova_throw_cancel_reason(nova_str msg, void* reason_ptr) {
    nova_last_error_set(msg, NOVA_THROW_CANCEL, NULL, NOVA_TID_NONE);  /* Ф.4 #5 */
    NovaFailFrame* _nova_land680 = nova_fail_landing();  /* #680 */
    if (_nova_land680) {
        _nova_land680->error_msg = msg;
        _nova_land680->error_kind = NOVA_THROW_CANCEL;
        _nova_land680->error_reason_ptr = reason_ptr;
        _nova_land680->error_user_payload = NULL;
        _nova_land680->error_user_type_id = NOVA_TID_NONE;
        _nova_land680->error_suppressed = NULL;  /* D158 */
        nova_fail_jump(_nova_land680);
    }
    /* [221.1 №431] Same "addressee already gone" case as nova_throw_cancel
     * above — `reason_ptr` needs no special handling here: nobody is left
     * to read it either. */
    _nova_cancel_no_handler();
}

/* ---- Plan 100.4.1 (D158): failable cleanup body — multi-error composition ----
 *
 * `nv_compose_suppressed(primary_frame, ...)` — appends a secondary error
 * (the one thrown by failable defer/errdefer/okdefer body) к chain'у
 * primary_frame->error_suppressed. Allocated в GC heap (chain выживает
 * scope unwinding в outer frame через nova_rethrow_with_suppressed).
 *
 * Generated C pattern (emit_defer для failable body):
 *
 *   NovaFailFrame _defer_frame; nova_fail_push(&_defer_frame);
 *   _defer_frame.error_suppressed = NULL;
 *   if (setjmp(_defer_frame.jmp) == 0) {
 *       <defer body>
 *       nova_fail_pop();
 *   } else {
 *       nova_fail_pop();
 *       if (_unwinding && _nova_fail_top) {
 *           nv_compose_suppressed(_nova_fail_top,
 *                                  _defer_frame.error_msg,
 *                                  _defer_frame.error_kind,
 *                                  _defer_frame.error_user_payload,
 *                                  _defer_frame.error_user_type_id);
 *       } else {
 *           nova_throw_typed(_defer_frame.error_msg,
 *                            _defer_frame.error_user_payload,
 *                            _defer_frame.error_user_type_id);
 *       }
 *   }
 *
 * `_unwinding` — codegen-emitted local флаг, set'нут когда fn's outer
 * fail-frame caught error и идёт cleanup-chain (LIFO defer execution).
 */
/* Identity uses the original address as a number, never to read bytes.
 * Comparing the owned bytes distinguishes changed contents at reused addresses. */
static inline bool nova_error_message_same(nova_str a, uintptr_t a_identity,
                                           nova_str b, uintptr_t b_identity) {
    return a_identity == b_identity && a.len == b.len
        && (a.ptr == b.ptr || a.len == 0 || memcmp(a.ptr, b.ptr, (size_t)a.len) == 0);
}

static inline void nv_compose_suppressed_identified(NovaFailFrame* primary,
                                                     nova_str msg, uintptr_t identity,
                                                     NovaThrowKind kind, void* user_payload,
                                                     NovaTypeId tid) {
    if (!primary) return;
    /* Plan 110.4.2 (D193): cycle-safety + depth-limit.
     * - Cycle-safety: identity check на msg.ptr + kind + user_payload
     *   prevents self-suppression cycles (Java JDK-8287921 lesson).
     * - Depth-limit 256: after 256 nodes, dalee compose silently no-op'ит
     *   (debugger can observe length truncation via NovaErrorChain count).
     */
    int depth = 0;
    for (NovaErrorChain* it = primary->error_suppressed; it && depth < 256; it = it->next, depth++) {
        /* Identity check: existing node points к same payload? */
        if (it->kind == kind && it->user_payload == user_payload
            && nova_error_message_same(it->msg, it->message_identity, msg, identity)) {
            return;  /* duplicate — silently skip (cycle-safety) */
        }
    }
    if (depth >= 256) {
        return;  /* depth-limit 256 reached — silently no-op (D193) */
    }
    NovaErrorChain* node = (NovaErrorChain*)nova_alloc(sizeof(NovaErrorChain));
    node->msg          = msg;
    node->message_identity = identity;
    node->kind         = kind;
    node->user_payload = user_payload;
    node->user_type_id = tid;
    node->next         = primary->error_suppressed;
    primary->error_suppressed = node;
}

static inline void nv_compose_suppressed(NovaFailFrame* primary, nova_str msg,
                                         NovaThrowKind kind, void* user_payload, NovaTypeId tid) {
    nv_compose_suppressed_identified(primary, msg, (uintptr_t)msg.ptr, kind, user_payload, tid);
}

/* `nova_rethrow_with_suppressed(frame)` — re-throw из inner frame в outer,
 * preserving (transferring ownership) of error_suppressed chain. Called
 * после `setjmp(_fn_frame.jmp) != 0` обработки — когда вся cleanup-chain
 * complete и нужно continue propagation upward. Frame's contents copied
 * to outer fail-frame; chain pointer transferred (single owner).
 *
 * `frame` уже popped (nova_fail_pop called); _nova_fail_top points to outer. */
static inline void nova_rethrow_with_suppressed(NovaFailFrame* frame) {
    /* ──────────────────────────────────────────────────────────────────
     * Plan 173 Ф.4 #6 (D158 model B): mirror the composed suppressed chain
     * into the thread-local `_nova_last_error` snapshot — the readable
     * "pocket". Model B keeps `primary` the sole in-effect carrier (a typed
     * `with Fail[Primary]` still catches; the effect never becomes
     * `Fail[MultiError]`); the accompanying cleanup-failures travel out of
     * band in this pocket and are read post-catch by the `suppressed()`
     * accessor. `nova_rethrow_with_suppressed` is the single transport
     * chokepoint (defer/consume TRANSPARENT terminal + panic/cancel via
     * nova_scope_exit), so mirroring here populates the pocket for whichever
     * outer fail-frame ultimately catches. A fresh `throw` resets the pocket
     * (nova_last_error_set → error_suppressed = NULL), so an empty chain here
     * surfaces as an empty pocket (task #7: no leak between unrelated catches;
     * the reset happens per originating throw). */
    _nova_last_error.frame.error_suppressed = frame->error_suppressed;
    NovaFailFrame* _nova_land680 = nova_fail_landing();  /* #680 */
    if (_nova_land680) {
        _nova_land680->error_msg          = frame->error_msg;
        _nova_land680->error_kind         = frame->error_kind;
        _nova_land680->error_reason_ptr   = frame->error_reason_ptr;
        _nova_land680->error_user_payload = frame->error_user_payload;
        _nova_land680->error_user_type_id = frame->error_user_type_id;
        _nova_land680->error_suppressed   = frame->error_suppressed;
        nova_fail_jump(_nova_land680);
    }
    /* No outer fail-frame — abort с dump (primary + chain). */
    fflush(stdout);
    nova_report_emit(frame->error_kind, "nova: unhandled Fail (D158 composite): ",
                     frame->error_msg, NULL, frame->error_suppressed);  /* D462 */
    abort();
}

/* ──────────────────────────────────────────────────────────────────
 * Plan 173 Ф.2.C (D314 §4): nova_scope_exit — ЕДИНАЯ точка терминальной
 * политики для scope-exit re-dispatch.
 * ──────────────────────────────────────────────────────────────────
 *
 * До Ф.2.C каждый scope-terminal сайт (with-Fail / defer-error / consume)
 * САМ решал `error_kind → transport` (PANIC→rethrow, CANCEL→cancel_reason,
 * USER→…). Дублированный per-frame kind-dispatch → класс дефекта «кадр забыл
 * kind» (напр. [M-172-with-fail-swallows-panic]: with-Fail проверял только
 * CANCEL, PANIC проваливался в USER-path и глотался — нарушение D13). Теперь
 * ОДИН helper владеет таблицей — ни один сайт не может «забыть» kind.
 *
 * `policy`:
 *   CATCH       — with-Fail terminal. Recoverable (USER/USER_TYPED) ловятся
 *                 handler'ом (helper возвращается, вызывающий ставит
 *                 result=default); PANIC (bug/abort-class D13) и CANCEL
 *                 (структурная отмена) НЕ ловятся — re-throw нагору.
 *   TRANSPARENT — defer/consume terminal. Любой не-Success kind проброшен.
 *
 * Таблица (D314 §4, приведена к факту Ф.2.C):
 *   error_kind        | transport
 *   ------------------|------------------------------------------------------
 *   PANIC             | nova_rethrow_with_suppressed(primary)  — kind=PANIC,
 *                     |   suppressed-chain СОХРАНЁН (не голый nv_panic, который
 *                     |   потерял бы chain; матчит post-B3-merge defer-kernel)
 *   CANCEL            | nova_rethrow_with_suppressed(primary)  — reason_ptr И
 *                     |   chain СОХРАНЕНЫ (rethrow копирует frame->error_reason_ptr,
 *                     |   строка ~214; эмпирически подтверждено §5)
 *   USER / USER_TYPED | CATCH → return (handler поймал; вызывающий → result=default)
 *                     | TRANSPARENT → nova_rethrow_with_suppressed(primary)
 *   Success           | no-op (sentinel; недостижим — frame инспектируется только
 *                     |   после throw, у NovaThrowKind нет success-значения)
 *
 * КОНТРАКТ: `primary` уже popped (nova_fail_pop сделан, _nova_fail_top → outer);
 * site-специфичный пролог (with-Fail: restore handlers/interrupt) выполнен ДО
 * вызова. Compose (nv_compose_suppressed / panic-dominance) остаётся в codegen —
 * helper делает ТОЛЬКО single-frame terminal transport. Для re-thrown kind НЕ
 * возвращается (longjmp через nova_rethrow_with_suppressed, либо abort с dump
 * если нет outer-frame). */
typedef enum {
    NOVA_SCOPE_EXIT_CATCH       = 0,  /* with-Fail: USER/USER_TYPED caught, PANIC/CANCEL re-thrown */
    NOVA_SCOPE_EXIT_TRANSPARENT = 1,  /* defer/consume: любой не-Success kind re-thrown */
} NovaScopeExitPolicy;

static inline void nova_scope_exit(NovaFailFrame* primary, NovaScopeExitPolicy policy) {
    if (primary->error_kind == NOVA_THROW_PANIC) {
        /* D13: panic = bug/abort-class — всегда пробрасывается (chain сохранён). */
        nova_rethrow_with_suppressed(primary);
        return;  /* unreachable */
    }
    if (primary->error_kind == NOVA_THROW_CANCEL) {
        /* Структурная отмена — reason_ptr сохраняется копией из frame (§5). */
        nova_rethrow_with_suppressed(primary);
        return;  /* unreachable */
    }
    /* USER / USER_TYPED — recoverable throw. */
    if (policy == NOVA_SCOPE_EXIT_TRANSPARENT) {
        nova_rethrow_with_suppressed(primary);
        return;  /* unreachable */
    }
    /* Registry 221.1 №2065 (D65 rule 2): this frame's `with Fail[E]` did not
     * run -- the throw is of another type, the dispatcher ran the handler
     * that takes it (further out), and the unwind stopped HERE only because
     * this is the nearest frame. The landing pad "the body's error was
     * handled" is false for it: pass the error on, untouched, without
     * another dispatch (the matching arm already ran). Same transport the
     * PANIC/CANCEL arms above use; a catch-all frame takes everything and
     * never reaches this. */
    if (!nova_fail_frame_accepts(primary)) {
        /* No frame further out: the value has no handler at all (D65 rule
         * 2, step 3). Report it as the dispatcher would have, and exit as a
         * program error (№436) -- not the abort of a composite dump. */
        if (!nova_fail_landing()) {
            fflush(stdout);
            if (primary->error_user_type_id != NOVA_TID_NONE) {
                nova_report_emit(NOVA_THROW_USER_TYPED, "nova: unhandled typed Fail ",
                                 primary->error_msg,
                                 nova_typeid_to_name(primary->error_user_type_id),
                                 primary->error_suppressed);  /* D462 */
            } else {
                nova_report_emit(NOVA_THROW_USER, "nova: unhandled Fail: ",
                                 primary->error_msg, NULL, primary->error_suppressed);
            }
            nova_exit_program_error();
        }
        nova_rethrow_with_suppressed(primary);
        return;  /* unreachable */
    }
    /* CATCH: handler отработал — вызывающий сам ставит result=default.
     * Ф.4 #5: the error is now caught & recovered — invalidate the stable
     * snapshot so a later value-`interrupt` does not resurrect it. */
    _nova_last_error.live = 0;
    nova_throw_trace_reset();  /* [M-173-error-return-trace]: ошибка поймана */
}

/* Accessors для MultiError prelude — count + indexed access на chain.
 * Caller (codegen MultiError @suppressed()) uses этих для materialize'а
 * Nova-side []Err array. */
/* Plan 173 Ф.5 п.2 (D192-РЕТРАКТ): 3-level resolution — источник ПОРОГА
 * watchdog-варна «fiber застрял в cleanup», НЕ прерывания (force-timeout
 * механизм удалён; cleanup всегда добегает — §3a completes-by-default).
 *
 * Уровни РЕАЛИЗОВАНЫ в codegen consume-prologue (emit_c.rs
 * Stmt::ConsumeScope), НЕ здесь:
 * - Level 1 (WithExitTimeout impl per type): compile-time check
 *   `method_overloads` на `exit_timeout_ms` → прямой вызов
 *   `Nova_<T>_method_exit_timeout_ms(binding)` (Plan 110.9.2 V1.1).
 * - Level 2 (Application effect handler): runtime-проверка
 *   `_nova_handler_Application` → `Nova_Application_default_exit_timeout_ms()`
 *   (Plan 110.4.6.a).
 * - Level 3: ЭТА функция — hardcoded fallback 5000 ms.
 *
 * Порог уходит в `nv_cleanup_watchdog_arm` (fibers.h) вокруг
 * cleanup-вызова + в overrun-флаг ResourceTrace exit-события (D185 amend). */
static inline int nv_resolve_exit_timeout_ms(void) {
    return 5000;  /* Level 3 fallback — порог варна (D192-ретракт). */
}

/* Plan 110.2.1.a (D188 R3): cancel-shield runtime — `nv_consume_enter_shield`
 * + `nv_consume_leave_shield` defined в fibers.h после NovaSpawnCtxBase
 * (нужен доступ к per-fiber state). Codegen-emitted call sites компилятся
 * после nova_rt.h inclusion, которое включает fibers.h транзитивно, так что
 * inline-определения видны в user TU. Прототипа здесь нет специально —
 * `static inline` в fibers.h не может быть forward-declared как non-static. */

static inline int nova_failframe_suppressed_count(const NovaFailFrame* frame) {
    if (!frame) return 0;
    int n = 0;
    const NovaErrorChain* c = frame->error_suppressed;
    while (c) { n++; c = c->next; }
    return n;
}

static inline NovaErrorChain* nova_failframe_suppressed_at(const NovaFailFrame* frame, int idx) {
    if (!frame) return NULL;
    NovaErrorChain* c = frame->error_suppressed;
    int i = 0;
    while (c && i < idx) { c = c->next; i++; }
    return c;
}

#define NOVA_TRY(frame)   (nova_fail_push(&(frame)), (frame).error_suppressed = NULL, setjmp((frame).jmp) == 0)
#define NOVA_CATCH(frame) (nova_fail_pop(), (frame).error_msg)
/* Plan 49 Ф.0: kind/reason accessors — read AFTER setjmp returned non-zero. */
#define NOVA_CATCH_KIND(frame)   ((frame).error_kind)
#define NOVA_CATCH_REASON(frame) ((frame).error_reason_ptr)
#define NOVA_THROW(msg)   nova_throw(nova_str_from_cstr(msg))

/* Plan 19, C7 (D85): postfix `!!` runtime helpers.
 *
 * `expr!!` на None бросает RuntimeNoneError (D85 prelude unit-тип,
 * фиксированное сообщение).
 */
static inline void nova_throw_runtime_none_error(void) {
    nova_throw(nova_str_from_cstr("RuntimeNoneError"));
}

/* Plan 19, C7 (D85): `expr!!` на Err(e) — бросает значение `e` через
 * Fail-эффект. Для bootstrap'а: если `e` — record `Error { msg str }`,
 * извлекаем msg; иначе — generic placeholder. В production-runtime
 * это будет typed throw через ErrorBox с runtime-type-info, но
 * bootstrap довольствуется string-based throw. Конкретный generated
 * C-код для `Err(e)!!` приводит сам к нужному типу: `Err(Error{...})`
 * передаётся через типизированный `nova_throw_str(e.msg)`.
 *
 * Generic helper для не-string Err — fallback к фиксированной строке.
 */
static inline void nova_throw_str(nova_str msg) {
    nova_throw(msg);
}

/* Plan 61 Ф.4: nova_throw_value placeholder УДАЛЁН. Codegen Result!!
 * теперь emit'тся либо как Nova_Fail_fail (bootstrap-erased Result где Err
 * = nova_str), либо как nova_throw_typed (после Plan 14/56 generic Result
 * mono'd). См. emit_c.rs ExprKind::Bang Nova_Result* branch.
 *
 * Если какой-то downstream код всё ещё ссылается на nova_throw_value —
 * это bug, должен быть переписан на nova_throw_typed (typed) или
 * Nova_Fail_fail (string). */

/* `?` operator stub — in generated code:
 *   result = expr_that_might_throw();
 *   (expr itself calls nova_throw if it fails, so ? is a no-op at call site)
 */

/* ---- Interrupt / with-block early exit ----
 *
 * `interrupt v` inside a handler method exits the enclosing `with` block
 * early, making the `with` expression evaluate to `v`.
 *
 * Implementation: each `with` block pushes a NovaInterruptFrame on a
 * thread-local stack. `interrupt v` stores v in the frame and longjmps.
 *
 * Generated pattern for  `let r = with Eff = h { body }`:
 *
 *   NovaInterruptFrame _iframe;
 *   nova_int _with_result;
 *   nova_interrupt_push(&_iframe);
 *   if (setjmp(_iframe.jmp) == 0) {
 *       ... install handler ...
 *       { body }
 *       ... restore handler ...
 *       _with_result = <body-value>;
 *   } else {
 *       ... restore handler ...
 *       _with_result = _iframe.value;
 *   }
 *   nova_interrupt_pop();
 */

/* Plan 39 Issue A: NovaInterruptFrame теперь хранит ДВА слота value —
 * `value` (nova_int / nova_bool / value-types, помещающихся в i64) и
 * `value_ptr` (void*, для pointer-types и heap-allocated value structs).
 *
 * Codegen выбирает слот по типу trail/interrupt expression:
 *   - int/bool/inline scalars → nova_interrupt(int_value) → slot value
 *   - pointer types (Nova_X*, NovaArray_X*) → nova_interrupt_ptr(p) → value_ptr
 *   - value structs (NovaOpt_X, NovaResult_X_E, etc.) → heap-allocate,
 *     передать pointer через nova_interrupt_ptr; reader разыменует.
 *
 * При normal-flow completion body эмиттер пишет ОДИН из слотов по типу;
 * при interrupt-path — читает тот же слот.
 *
 * Mutually-exclusive: только один путь активен в любой `with`-блок.
 * `value` и `value_ptr` независимые поля — codegen знает какое читать. */
/* Plan 61 followup #1: iframe kind. WITHBLOCK = default (`with X = h { ... }`
 * frame, terminal target для interrupt). DEFER_SCOPE = transparent frame
 * pushed defer codegen — intercepts interrupt, runs cleanup, re-issues.
 * Используется nova_interrupt для cross-effect throw routing: skip
 * intermediate with-block frames до owner, BUT preserve defer frames в
 * cleanup chain. */
#define NOVA_IFRAME_WITHBLOCK    0
#define NOVA_IFRAME_DEFER_SCOPE  1

typedef struct NovaInterruptFrame {
    jmp_buf jmp;
    nova_int value;
    void*    value_ptr;        /* Plan 39 Issue A: non-int / non-bool результат */
    int      kind;             /* Plan 61 fu#1: NOVA_IFRAME_* */
    struct NovaInterruptFrame* prev;
    /* Saved _nova_current_handler_iframe at push time — restored by
     * nova_interrupt before longjmp so a stale handler-arm pointer never
     * leaks past the with-block boundary. See effects.c for why this is
     * necessary when interrupt fires inside a Fail handler body. */
    struct NovaInterruptFrame* saved_handler_iframe;
    /* #1402 (TAIL, same discipline as NovaFailFrame.arm_shield): a with-block
     * frame puts back the handler slots its block installed -- `restore` is
     * generated per block and reads the saved values from `restore_prevs`.
     * NULL for defer frames. Run only through nova_interrupt_leave(). */
    void (*restore)(void** prevs);
    void** restore_prevs;
} NovaInterruptFrame;

#ifdef _MSC_VER
__declspec(thread) extern NovaInterruptFrame* _nova_interrupt_top_tls;
/* Plan 61 followup #1: handler-arm interrupt context. Set ДО invoke
 * handler-arm body в Nova_Fail_fail / nova_throw_typed; restored после.
 * `interrupt v` в handler-arm body использует этот slot вместо
 * _nova_interrupt_top — иначе cross-effect throw в handler-arm
 * (outer Fail handler делает `interrupt v`) jump'тся в inner with-block
 * вместо outer's. См. simplifications [M-plan-61-cross-effect-throw]
 * resolution. */
__declspec(thread) extern NovaInterruptFrame* _nova_current_handler_iframe_tls;
#else
extern __thread NovaInterruptFrame* _nova_interrupt_top_tls;
extern __thread NovaInterruptFrame* _nova_current_handler_iframe_tls;
#endif
/* Registry 221.1 №1988 (class): both are fiber-scoped and re-read per access. */
static inline NOVA_NOINLINE NovaInterruptFrame** nova_interrupt_top_slot(void) {
    NOVA_SLOT_BARRIER();
    return &_nova_interrupt_top_tls;
}
#define _nova_interrupt_top (*nova_interrupt_top_slot())
static inline NOVA_NOINLINE NovaInterruptFrame** nova_handler_iframe_slot(void) {
    NOVA_SLOT_BARRIER();
    return &_nova_current_handler_iframe_tls;
}
#define _nova_current_handler_iframe (*nova_handler_iframe_slot())

static inline void nova_interrupt_push(NovaInterruptFrame* f) {
    /* Default kind = WITHBLOCK. Caller can override (см.
     * nova_interrupt_push_defer для defer scopes). */
    f->kind = NOVA_IFRAME_WITHBLOCK;
    f->prev = _nova_interrupt_top;
    f->saved_handler_iframe = _nova_current_handler_iframe;
    f->restore = NULL;
    _nova_interrupt_top = f;
}

/* #1402: a with-block's frame, carrying how to take its handlers back out. */
static inline void nova_interrupt_push_with(NovaInterruptFrame* f,
                                            void (*restore)(void**), void** prevs) {
    nova_interrupt_push(f);
    f->restore = restore;
    f->restore_prevs = prevs;
}

/* #1402: THE door out of a with-block, for every exit path -- fall-through,
 * `interrupt`, `return`/`break`/`continue`/`?` (codegen), and an interrupt
 * that nova_interrupt() routes PAST this frame to an outer owner. Before it,
 * only fall-through restored the handlers: an early exit left the block's
 * handler installed and its (soon dead) frame on this stack. Resetting to
 * `f->prev` instead of popping one level also drops frames a longjmp left
 * above `f` -- the same hard reset `_nova_fail_top = ff.prev` does. */
static inline void nova_interrupt_leave(NovaInterruptFrame* f) {
    if (f->restore) f->restore(f->restore_prevs);
    _nova_interrupt_top = f->prev;
}

/* Plan 61 followup #1: defer-scope push — sets kind=DEFER_SCOPE так что
 * nova_interrupt при cross-effect routing preserves defer cleanup chain.
 * Plan 173 Ф.4 #6: value/value_ptr ZEROED — the defer intercept re-issues by
 * probing `value_ptr` (pointer-route if non-NULL); stack-garbage value_ptr
 * would silently reroute an int-valued interrupt through the pointer slot
 * (garbage result). nova_interrupt/interrupt_ptr set exactly ONE slot, so
 * the other must be deterministically zero. */
static inline void nova_interrupt_push_defer(NovaInterruptFrame* f) {
    f->kind = NOVA_IFRAME_DEFER_SCOPE;
    f->value = 0;
    f->value_ptr = NULL;
    f->restore = NULL;
    f->prev = _nova_interrupt_top;
    f->saved_handler_iframe = _nova_current_handler_iframe;
    _nova_interrupt_top = f;
}

static inline void nova_interrupt_pop(void) {
    if (_nova_interrupt_top) _nova_interrupt_top = _nova_interrupt_top->prev;
}

/* nova_interrupt forward-declared here as a real C-function; defined in
 * fibers.h after NovaFiberQueue is complete (needs _nova_active_scope and
 * fiber error machinery for the cross-mco-boundary case). */
void nova_interrupt(nova_int value);

/* Plan 39 Issue A: pointer-variant interrupt. Hands pointer/value-struct-ptr
 * to the `with`-block result slot. See NovaInterruptFrame.value_ptr. */
void nova_interrupt_ptr(void* value);

/* ---- Test support ---- *
 *
 * Each test block runs inside a setjmp frame. If nova_assert() fails,
 * it longjmps back to the test runner with the failed expression string.
 *
 * Generated code pattern for  test "name" { body }:
 *
 *   static void nova_test_name_impl(void) {
 *       body
 *   }
 *
 *   // In runner:
 *   NovaTestFrame _tf;
 *   _nova_test_frame = &_tf;
 *   if (setjmp(_tf.jmp) == 0) {
 *       nova_test_name_impl();
 *       printf("  PASS: name\n");
 *   } else {
 *       printf("  FAIL: name — %s\n", _tf.fail_msg);
 *       _nova_tests_failed++;
 *   }
 *   _nova_test_frame = NULL;
 */

typedef struct NovaTestFrame {
    jmp_buf jmp;
    const char* fail_msg;
} NovaTestFrame;

#ifdef _MSC_VER
__declspec(thread) extern NovaTestFrame* _nova_test_frame;
#else
extern __thread NovaTestFrame* _nova_test_frame;
#endif

/* Plan 173 Ф.6 (D348): substring-матч для panics-клаузулы теста —
 * (ptr,len)-окно (nova_str НЕ гарантирует NUL-terminator). needle —
 * C-литерал паттерна (NUL-terminated). Пустой needle матчит всё
 * («любая паника»). Case-sensitive (D89-семантика). */
static inline int nova_test_msg_contains(const char* hay, size_t hay_len,
                                         const char* needle) {
    size_t nlen = 0;
    while (needle[nlen]) nlen++;
    if (nlen == 0) return 1;
    if (!hay || hay_len < nlen) return 0;
    for (size_t i = 0; i + nlen <= hay_len; i++) {
        size_t j = 0;
        while (j < nlen && hay[i + j] == needle[j]) j++;
        if (j == nlen) return 1;
    }
    return 0;
}

/* Forward decl: defined later in nova_rt.h once mco is included.
 * We test "are we inside a fiber" to decide where assertion failure lands. */
int nova_in_fiber(void);

/* Plan 140.1 Ф.2 (D13 amend): location-first assert diagnostic.
 *   - assert(cond):            "<file>:<line>: assert failed: <expr>"
 *   - assert(cond, "msg"):     "<file>:<line>: assert failed: <msg> (<expr>)"
 * `file`/`line` are auto-supplied by codegen (`__FILE__`-equivalent Nova
 * `file:line`); the user never embeds the location. `user_msg == NULL`
 * → no message. `debug_assert` lowers through the same helper (the
 * debug-only gate is a codegen concern, not a text difference). The
 * formatted message is heap-copied before longjmp so it survives the
 * stack unwind (the previous variant stored the bare `expr_str` pointer,
 * which was a static string literal; the formatted buffer is on the
 * stack and must be promoted). */
/* Plan 280 E3 (D468): copy a Nova string's bytes into a caller-provided
 * buffer and NUL-terminate, for the location doors that print with "%s".
 * `CallerLoc.file` is a `nova_str` ({ptr,len}) and NOT guaranteed
 * NUL-terminated: `caller_loc()` yields interned static literals that happen
 * to be, but a hand-built `CallerLoc { file: <slice>, line: n }` is not.
 * Truncates rather than overflowing; only ever reached on a failure path. */
static inline const char* nova_loc_cstr(nova_str s, char* buf, size_t cap) {
    size_t n = (size_t)(s.len < 0 ? 0 : s.len);
    if (n > cap - 1) n = cap - 1;
    if (n && s.ptr) memcpy(buf, s.ptr, n);
    buf[n] = '\0';
    return buf;
}

static inline void nova_assert_fail(char* msg)
{
    /* №679: `buf` — стековый; fail-frame увозит сообщение через longjmp с
     * ЭТОГО же кадра, а дальше — через слот родителя на ДРУГОЙ поток.
     * Копия в кучу делается ОДИН раз здесь — именно то, что doc-комментарий
     * функции утверждал и до этой правки. Цена — один nova_alloc на и без
     * того фатальном пути. */
    char* msg_heap;
    {
        size_t n = 0;
        while (msg[n]) n++;
        msg_heap = (char*)nova_alloc(n + 1);
        for (size_t i = 0; i <= n; i++) msg_heap[i] = msg[i];
    }
    /* №679 kill-switch: hand out the STACK buffer, exactly as before the
     * fix, so the fixtures can be shown to redden on the same binary. */
    if (nova_env_present("NOVA_KILL_ASSERT_MSG_HEAP")) { msg_heap = msg; }
    /* Inside a fiber: route through the nearest NovaFailFrame so longjmp
     * stays on the fiber's own stack — never crosses the mco boundary.
     * Spawn-entry pushes a per-fiber fail-frame; supervised_run re-throws
     * on main flow via nova_throw, which the test runner's _tf_fail catches.
     * On main flow (no fiber): route to _nova_test_frame as before. */
    NovaFailFrame* _nova_land680 = nova_fail_landing();  /* #680 */
    if (nova_in_fiber() && _nova_land680) {
        nova_last_error_set(nova_str_from_cstr(msg_heap), NOVA_THROW_PANIC,
                            NULL, NOVA_TID_NONE);  /* Ф.4 #5 */
        _nova_land680->error_msg = nova_str_from_cstr(msg_heap);  /* №679 */
        /* Plan 140.3 (D13 amend): assert failure is a PANIC-class failure
         * (spec D13: "assert failure = panic"), identical to nv_panic and
         * contract violations. Tag error_kind so ConsumeScope/supervised
         * classify the caught error as Panic(msg), not a recoverable
         * Failure(msg). */
        _nova_land680->error_kind = NOVA_THROW_PANIC;
        nova_fail_jump(_nova_land680);
    }
    if (_nova_test_frame) {
        /* №679: копия уже сделана выше — ОДНА на все ветки,
         * а не только для этой одной. */
        _nova_test_frame->fail_msg = msg_heap;
        longjmp(_nova_test_frame->jmp, 1);
    }
    fprintf(stderr, "%s\n", msg);
    abort();
}

static inline void nova_assert_loc(
    nova_bool cond,
    const char* expr_str,
    const char* file,
    int line,
    const char* user_msg)
{
    if (!cond) {
        /* D13: a failed assertion is a panic, including during unwind.
         * CallerLoc can pass a stack buffer that cannot survive longjmp. */
        nova_throw_site_set_dominant_s(nova_str_from_cstr(file), line);
        char buf[512];
        if (user_msg) {
            snprintf(buf, sizeof(buf),
                "%s:%d: assert failed: %s (%s)",
                file, line, user_msg, expr_str);
        } else {
            snprintf(buf, sizeof(buf),
                "%s:%d: assert failed: %s",
                file, line, expr_str);
        }
        nova_assert_fail(buf);
    }
}

/* Back-compat 2-arg wrapper (no location, no message). Retained so any
 * legacy call site that still emits `nova_assert(cond, "expr")` keeps
 * compiling; codegen now emits `nova_assert_loc(...)` with file/line. */
static inline void nova_assert(nova_bool cond, const char* expr_str) {
    nova_assert_loc(cond, expr_str, "<unknown>", 0, NULL);
}

/* Registry #2384 (D468, "the message carries both places"). The check-point
 * tail used to be printed LAST into a fixed 1024-byte buffer, so a long
 * message pushed it out: 1100 characters left only the caller's place --
 * the position the fix existed to keep. Now the tail is built apart, the
 * head gets `sizeof(buf) - tail_len` characters, and the tail is appended
 * after the head. A long message is cut short; the tail stays.
 *
 * `nova_place_tail`: build " [in <fn> at <file>:<line>]" into `tail`,
 * return its byte length. On overflow keep the line and path suffix.
 * Neither the name prefix nor the file suffix may split a UTF-8 character.
 * `nova_append_tail`: put that tail right after the head in `buf`. The head
 * was limited to leave room, so nothing is cut here. */
static inline size_t nova_place_tail(
    char* tail,
    size_t cap,
    const char* fn_name,
    const char* site_file,
    int site_line)
{
    int n = snprintf(tail, cap, " [in %s at %s:%d]", fn_name, site_file, site_line);
    if (n < 0) return 0;
    if ((size_t)n < cap) return (size_t)n;

    /* Reserve punctuation, two ellipses, a signed line number and NUL. */
    if (cap <= 40) return 0;
    size_t room = cap - 40;
    size_t name = strlen(fn_name);
    size_t path = strlen(site_file);
    size_t keep = path < room / 2 ? room - path : room / 2;
    if (keep > name) keep = name;
    while (keep && ((unsigned char)fn_name[keep] & 0xc0) == 0x80) keep--;
    const char* suffix = site_file;
    if (path > room - keep) {
        suffix += path - (room - keep);
        while (((unsigned char)*suffix & 0xc0) == 0x80) suffix++;
    }
    n = snprintf(tail, cap, " [in %.*s%s at %s%s:%d]", (int)keep, fn_name,
                 keep < name ? "..." : "", suffix != site_file ? "..." : "",
                 suffix, site_line);
    return n < 0 || (size_t)n >= cap ? 0 : (size_t)n;
}

static inline void nova_append_tail(char* buf, size_t cap, const char* tail, size_t tl)
{
    size_t len = strlen(buf);
    if (len + 1 >= cap) return;
    if (tl > cap - 1 - len) tl = cap - 1 - len;
    memcpy(buf + len, tail, tl);
    buf[len + tl] = '\0';
}

/* Registry #2384: after the head was snprintf'd into a limited room, drop a
 * trailing PARTIAL UTF-8 sequence, so a cut multibyte message ends on a
 * character boundary instead of printing a broken byte. A complete character
 * that happens to end at the limit is kept. `limit` is the room
 * the head had (including its NUL); `written` is snprintf's return value.
 * Nothing to do unless the head was actually cut. */
static inline void nova_head_utf8_align(char* buf, size_t limit, int written)
{
    if (written < 0 || (size_t)written < limit || limit < 3) return;
    unsigned char* end = (unsigned char*)buf + (limit - 1);                /* one past the last stored byte */
    unsigned char* p = end - 1;
    while (p > (unsigned char*)buf && (*p & 0xC0) == 0x80) p--;             /* back to the lead byte */
    if ((*p & 0xC0) == 0x80) return;                                       /* no lead byte found: not a cut sequence */
    size_t need = (*p < 0x80) ? 1 : ((*p & 0xE0) == 0xC0) ? 2 : ((*p & 0xF0) == 0xE0) ? 3 : ((*p & 0xF8) == 0xF0) ? 4 : 1;
    /* the sequence is cut iff fewer than `need` bytes were stored; a complete
     * character that happens to end at the limit is left alone */
    if ((size_t)(end - p) < need) *p = '\0';
}

/* Plan 280 E3 (D468), "the message carries both places" (Plan 296 finding 34):
 * `assert` inside a function that declares a `CallerLoc` parameter reports
 * the CALLER's location first; the assert's own physical check point is the
 * tail, exactly as for a contract:
 *   "<caller file>:<line>: assert failed: [<msg> (]<expr>[)] [in <fn> at <file>:<line>]"
 * Without the tail the second place was lost. `fn_name` is the enclosing
 * function's source name as codegen holds it. The buffer is 1024, not the
 * 512 of the location-less door: truncation cuts the END, which is where the
 * second place lives, and it is KEPT: the head is limited to leave room and
 * `nova_append_tail` puts the tail after it (registry #2384). `file` is a `nova_str` (not NUL-terminated), rendered
 * into a stack buffer inside the snprintf call -- nothing outlives this frame.
 * The condition is NOT re-evaluated: the branch is on the `cond` value the
 * caller already computed. */
static inline void nova_assert_loc_s(
    nova_bool cond,
    const char* expr_str,
    nova_str file,
    int line,
    const char* fn_name,
    const char* site_file,
    int site_line,
    const char* user_msg)
{
    if (!cond) {
        char fbuf[260];
        char tail[640];
        char buf[1024];
        size_t tail_len = nova_place_tail(tail, sizeof(tail), fn_name, site_file, site_line);
        if (user_msg) {
            nova_head_utf8_align(buf, sizeof(buf) - tail_len, snprintf(buf, sizeof(buf) - tail_len,
                "%s:%d: assert failed: %s (%s)",
                nova_loc_cstr(file, fbuf, sizeof(fbuf)), line, user_msg, expr_str));
        } else {
            nova_head_utf8_align(buf, sizeof(buf) - tail_len, snprintf(buf, sizeof(buf) - tail_len,
                "%s:%d: assert failed: %s",
                nova_loc_cstr(file, fbuf, sizeof(fbuf)), line, expr_str));
        }
        nova_append_tail(buf, sizeof(buf), tail, tail_len);
        nova_assert_fail(buf);
    }
}


/* nv_panic(msg) — D13: смерть текущего fiber'а.
 *
 * Routing: fail-frame первым (не зависит от fiber-контекста — defer/errdefer
 * на main flow тоже должны отработать); затем тест-frame; иначе stderr + abort.
 *
 * Ранее был guard `nova_in_fiber()` перед fail-frame — это не позволяло
 * errdefer'ам срабатывать на panic() на main flow. Теперь симметрично
 * с nova_throw: fail-frame проверяется первым всегда.
 *
 * `nv_panic` не возвращается (тип Never в Nova). C-сигнатура void,
 * потому что longjmp/abort не возвращаются по определению.
 *
 * См. spec/decisions/08-runtime.md → D13 (panic — fiber-уровень). */
/* Plan 201: explicit-suppressed variant — см. nova_throw_ex. `nv_panic`
 * historically did not carry a suppressed chain into `_nova_fail_top`
 * itself (only into the `_nova_last_error` snapshot the `.suppressed()`
 * accessor reads); this preserves that behavior while removing the
 * ambient relay. */
/* Typed PANIC follows the plain panic route. The caller boxes the payload. */
static inline void nv_panic_payload_ex(nova_str msg, void* boxed_payload,
                                       NovaTypeId tid, NovaErrorChain* suppressed) {
    nova_last_error_set_ex(msg, NOVA_THROW_PANIC, boxed_payload, tid, suppressed);
    NovaFailFrame* _nova_land680 = nova_fail_landing();  /* #680 */
    if (_nova_land680) {
        _nova_land680->error_msg = msg;
        /* Plan 110.1.4.g (D188): mark frame's error_kind = PANIC so
         * ConsumeScope codegen может construct Panic(msg) variant вместо
         * Failure(msg). Сохраняем backwards compatibility: existing
         * defer/errdefer code не reads NOVA_THROW_PANIC специально
         * (treated as throw для cleanup-cascade purposes). */
        _nova_land680->error_kind = NOVA_THROW_PANIC;
        _nova_land680->error_user_payload = boxed_payload;
        _nova_land680->error_user_type_id = tid;
        if (boxed_payload != NULL && tid != NOVA_TID_NONE) {
            _nova_land680->error_reason_ptr = NULL;
            _nova_land680->error_suppressed = suppressed;
        }
        nova_fail_jump(_nova_land680);
    }
    if (_nova_test_frame) {
        /* Аллоцируем буфер, чтобы сообщение пережило stack frame caller'а.
         * msg.ptr может указывать на stack-temporary (literal в test-функции). */
        char* buf = (char*)nova_alloc(msg.len + 8);
        memcpy(buf, "panic: ", 7);
        if (msg.len > 0) memcpy(buf + 7, msg.ptr, msg.len);
        buf[msg.len + 7] = 0;
        _nova_test_frame->fail_msg = buf;
        longjmp(_nova_test_frame->jmp, 1);
    }
    nova_report_emit(NOVA_THROW_PANIC, "panic: ", msg, NULL, suppressed);  /* D462 */
    nova_exit_program_error();  /* №436: ошибка ПРОГРАММЫ — управляемый выход, не авария */
}

static inline void nv_panic_ex(nova_str msg, NovaErrorChain* suppressed) {
    nv_panic_payload_ex(msg, NULL, NOVA_TID_NONE, suppressed);
}

static inline void nv_panic(nova_str msg) {
    nv_panic_ex(msg, NULL);
}

/* Plan 33.8 Ф.1.2: checked знаковая `int`-арифметика.
 *
 * Переполнение `int` (i64) — `panic` (spec 04-effects.md, D13), а НЕ
 * молчаливый wrap или C-UB. Это делает безграничную SMT-кодировку `int`
 * в верификаторе sound: верифицированная функция либо вернёт истинный
 * математический результат, либо умрёт паникой — ложного (обёрнутого)
 * значения она вернуть не может.
 *
 * Plan 206 Ф.1b (D423, решение A, 2026-07-15, REVISES this comment's old
 * claim): sized-типы (u8/u16/u32/u64/uint/i8/i16/i32/i64) БОЛЬШЕ НЕ имеют
 * wrap-around семантику (та была Plan 33.7 — retracted). Trap-дефолт
 * теперь ЕДИНЫЙ для ВСЕХ членов `Ints` (protocols.nv) — консистентность с
 * уже-трапящим `int`, закрывает signed-C-UB И тихий unsigned-wrap.
 * Z3-элизия (`--contracts=optimized`, D140.4) снимает доказуемо-безопасные
 * проверки, как и для `int` — safety без rustового release-wrap-налога.
 * См. `NOVA_DEFINE_CHECKED_OPS` ниже для sized-вариантов.
 *
 * `__builtin_*_overflow` пишут результат в `*r` всегда (даже при
 * переполнении — обёрнутое значение), поэтому `return r` определён. */
#define NOVA_INT_OVF_PANIC(lit) \
    nv_panic(nova_str_of(  (lit),  sizeof(lit) - 1 ))

static inline nova_int nova_int_checked_add(nova_int a, nova_int b) {
    nova_int r;
    if (__builtin_add_overflow(a, b, &r)) NOVA_INT_OVF_PANIC("integer overflow: +");
    return r;
}
static inline nova_int nova_int_checked_sub(nova_int a, nova_int b) {
    nova_int r;
    if (__builtin_sub_overflow(a, b, &r)) NOVA_INT_OVF_PANIC("integer overflow: -");
    return r;
}
static inline nova_int nova_int_checked_mul(nova_int a, nova_int b) {
    nova_int r;
    if (__builtin_mul_overflow(a, b, &r)) NOVA_INT_OVF_PANIC("integer overflow: *");
    return r;
}

/* Plan 206 Ф.1b (D423): sized-int trap-default (решение A, Swift-модель) —
 * `nova_<T>_checked_add/sub/mul` mirror `nova_int_checked_*` above for every
 * OTHER `Ints` member (i8/i16/i32/i64/u8/u16/u32/u64/uint). `emit_c.rs`
 * lowers typed `+`/`-`/`*` into these (was: raw C operator — signed-UB for
 * i8..i64, silent wrap for u8..u64/uint). Unsigned overflow (wrap upward)
 * traps too — `__builtin_add_overflow` detects it identically to signed. */
#define NOVA_DEFINE_CHECKED_OPS(NAME, CTYPE) \
    static inline CTYPE nova_##NAME##_checked_add(CTYPE a, CTYPE b) { \
        CTYPE r; \
        if (__builtin_add_overflow(a, b, &r)) NOVA_INT_OVF_PANIC("integer overflow: +"); \
        return r; \
    } \
    static inline CTYPE nova_##NAME##_checked_sub(CTYPE a, CTYPE b) { \
        CTYPE r; \
        if (__builtin_sub_overflow(a, b, &r)) NOVA_INT_OVF_PANIC("integer overflow: -"); \
        return r; \
    } \
    static inline CTYPE nova_##NAME##_checked_mul(CTYPE a, CTYPE b) { \
        CTYPE r; \
        if (__builtin_mul_overflow(a, b, &r)) NOVA_INT_OVF_PANIC("integer overflow: *"); \
        return r; \
    }

NOVA_DEFINE_CHECKED_OPS(i8,   int8_t)
NOVA_DEFINE_CHECKED_OPS(i16,  int16_t)
NOVA_DEFINE_CHECKED_OPS(i32,  int32_t)
NOVA_DEFINE_CHECKED_OPS(i64,  int64_t)
NOVA_DEFINE_CHECKED_OPS(u8,   nova_byte)
NOVA_DEFINE_CHECKED_OPS(u16,  uint16_t)
NOVA_DEFINE_CHECKED_OPS(u32,  uint32_t)
NOVA_DEFINE_CHECKED_OPS(u64,  uint64_t)
NOVA_DEFINE_CHECKED_OPS(uint, nova_uint)

#undef NOVA_DEFINE_CHECKED_OPS

/* Plan 206.1 (D423.1): `/`/`%`/unary-neg trap-guard helpers. Sibling of the
 * `nova_<T>_checked_add/sub/mul` family above but a DIFFERENT failure mode —
 * there is no `__builtin_*_overflow` for division (D423.1 §Мотив: "@overflowing_*
 * сюда НЕ применим напрямую"), so the guard is a plain comparison, not a HW
 * flag:
 *   - `b == 0`               → panic "division by zero" (ALWAYS, domain error,
 *     not an overflow — fires for both `/` and `%`, signed AND unsigned).
 *   - signed `a == T.MIN && b == -1` → panic "division overflow" (quotient
 *     doesn't fit; on x86 this is the SAME hardware fault as div-by-zero —
 *     `idiv` traps `#DE` for both, so both must be guarded before the C `/`/
 *     `%` operator ever executes). Mathematically the true remainder for this
 *     exact pair IS representable (0) but the trap fires anyway — x86 `idiv`
 *     computes quotient+remainder in one instruction and faults on the
 *     quotient overflow regardless, so `%` needs the identical guard as `/`.
 *   - unsigned division/remainder CANNOT overflow (mathematically always
 *     representable) — only the `b == 0` guard applies, no MIN/-1 case exists.
 *   - unary `-x` (signed only — unsigned negation is well-defined two's-
 *     complement wraparound per the C standard, never UB, so it keeps the
 *     raw C operator unchanged): `x == T.MIN` → panic "negation overflow".
 * See spec/decisions/04-effects.md D423.1 + docs/plans/206.1-div-neg-trap.md. */
static inline nova_int nova_int_checked_div(nova_int a, nova_int b) {
    if (b == 0) NOVA_INT_OVF_PANIC("division by zero");
    if (a == INTPTR_MIN && b == -1) NOVA_INT_OVF_PANIC("division overflow");
    return a / b;
}
static inline nova_int nova_int_checked_rem(nova_int a, nova_int b) {
    if (b == 0) NOVA_INT_OVF_PANIC("division by zero");
    if (a == INTPTR_MIN && b == -1) NOVA_INT_OVF_PANIC("division overflow");
    return a % b;
}
static inline nova_int nova_int_checked_neg(nova_int a) {
    if (a == INTPTR_MIN) NOVA_INT_OVF_PANIC("negation overflow");
    return -a;
}

/* Signed sized types: full guard (b==0 + MIN/-1) on div/rem, plus neg-guard
 * (x==MIN) for the raw unary `-` operator. */
#define NOVA_DEFINE_CHECKED_SIGNED_DIVMODNEG(NAME, CTYPE, MINVAL) \
    static inline CTYPE nova_##NAME##_checked_div(CTYPE a, CTYPE b) { \
        if (b == 0) NOVA_INT_OVF_PANIC("division by zero"); \
        if (a == (MINVAL) && b == -1) NOVA_INT_OVF_PANIC("division overflow"); \
        return a / b; \
    } \
    static inline CTYPE nova_##NAME##_checked_rem(CTYPE a, CTYPE b) { \
        if (b == 0) NOVA_INT_OVF_PANIC("division by zero"); \
        if (a == (MINVAL) && b == -1) NOVA_INT_OVF_PANIC("division overflow"); \
        return a % b; \
    } \
    static inline CTYPE nova_##NAME##_checked_neg(CTYPE a) { \
        if (a == (MINVAL)) NOVA_INT_OVF_PANIC("negation overflow"); \
        return -a; \
    }

NOVA_DEFINE_CHECKED_SIGNED_DIVMODNEG(i8,  int8_t,  INT8_MIN)
NOVA_DEFINE_CHECKED_SIGNED_DIVMODNEG(i16, int16_t, INT16_MIN)
NOVA_DEFINE_CHECKED_SIGNED_DIVMODNEG(i32, int32_t, INT32_MIN)
NOVA_DEFINE_CHECKED_SIGNED_DIVMODNEG(i64, int64_t, INT64_MIN)

#undef NOVA_DEFINE_CHECKED_SIGNED_DIVMODNEG

/* Unsigned sized types: `b == 0`-guard only (overflow impossible — no MIN/-1
 * case, no neg-guard — raw unsigned negation never traps, see comment above). */
#define NOVA_DEFINE_CHECKED_UNSIGNED_DIVMOD(NAME, CTYPE) \
    static inline CTYPE nova_##NAME##_checked_div(CTYPE a, CTYPE b) { \
        if (b == 0) NOVA_INT_OVF_PANIC("division by zero"); \
        return a / b; \
    } \
    static inline CTYPE nova_##NAME##_checked_rem(CTYPE a, CTYPE b) { \
        if (b == 0) NOVA_INT_OVF_PANIC("division by zero"); \
        return a % b; \
    }

NOVA_DEFINE_CHECKED_UNSIGNED_DIVMOD(u8,   nova_byte)
NOVA_DEFINE_CHECKED_UNSIGNED_DIVMOD(u16,  uint16_t)
NOVA_DEFINE_CHECKED_UNSIGNED_DIVMOD(u32,  uint32_t)
NOVA_DEFINE_CHECKED_UNSIGNED_DIVMOD(u64,  uint64_t)
NOVA_DEFINE_CHECKED_UNSIGNED_DIVMOD(uint, nova_uint)

#undef NOVA_DEFINE_CHECKED_UNSIGNED_DIVMOD

/* 221.1 №1418: immediate process exit — the one terminal path for the two
 * exits whose contract is "no cleanup" (D13 builtin `exit(code, msg)` and std
 * `os.exit_process`, both specified as Go `os.Exit` / Rust `process::exit`).
 *
 * `exit()` is NOT immediate here: it runs the atexit chain, and the runtime
 * registers `nova_runtime_drain_orphans` there (runtime.c,
 * `_orphan_scope_ensure_init`) — a drain that waits for every `detach`ed fiber
 * to finish. A fiber parked for good (a server's `accept()`) never does, so
 * the "immediate" exit hung in `pre-exit-drain` (dump at 10 s, then forever),
 * and a second exit issued meanwhile (a watchdog fiber) re-entered `exit()`,
 * which is undefined behaviour. The orphan drain belongs to a NORMAL end of
 * `main` — emitted main() drains explicitly before shutdown — not to these.
 *
 * stdio is flushed first (the contract says "after flushing stdout/stderr");
 * `_exit` then skips atexit, as `nova_cancel_token_bind` already does for the
 * same reason (a live worker pool, fibers.h). */
static inline void nova_process_exit_now(int code) {
    fflush(stdout);
    fflush(stderr);
    _exit(code);
}

/* nv_exit(code, msg) — D13: смерть всего процесса.
 *
 * exit это финальная точка — НЕ routes через fail-frame (handler-ом не
 * перехватывается). Не вызывает defer'ы / destructor'ы / handler'ы:
 * процесс гасится с указанным exit code, стек не разворачивается
 * (как C exit, Go os.Exit, Rust std::process::exit).
 *
 * Исключение — тесты: в тест-frame'е перехватываем через longjmp,
 * чтобы один exit не убил всю прогонку. Это деталь test-runner'а,
 * не часть языкового контракта.
 *
 * `nv_exit` не возвращается (тип Never в Nova).
 *
 * См. spec/decisions/08-runtime.md → D13 (exit — process-уровень). */
static inline void nv_exit(nova_int code, nova_str msg) {
    if (_nova_test_frame) {
        /* Format: "exit(N): msg" — аллоцируем достаточный буфер.
         * 32 байт хватит на "exit(<int64>): " + null. */
        size_t cap = msg.len + 32;
        char* buf = (char*)nova_alloc(cap);
        /* gcc 14+ makes -Wincompatible-pointer-types error-by-default: a bare
         * `""` string literal is `char*` in C, but msg.ptr is `const uint8_t*`
         * (nova_str ABI, vtables.h) — the ternary needs both arms to agree.
         * Cast-only, no behavior change (clang accepted the mismatch silently). */
        int written = snprintf(buf, cap, "exit(%lld): %.*s",
                               (long long)code, (int)msg.len,
                               msg.len > 0 ? msg.ptr : (const uint8_t*)"");
        if (written < 0) buf[0] = 0;
        _nova_test_frame->fail_msg = buf;
        longjmp(_nova_test_frame->jmp, 1);
    }
    /* Production-runtime: msg в stderr (если непустой) + exit(code). */
    if (msg.len > 0) {
        fwrite(msg.ptr, 1, msg.len, stderr);
        fwrite("\n", 1, 1, stderr);
    }
    nova_process_exit_now((int)code);  /* №1418: no atexit orphan drain */
}

/* ---- Generic effect handler vtable ---- *
 *
 * Each effect type is represented as a pointer to a struct of function
 * pointers (vtable). The `with Effect = handler { ... }` block installs
 * the vtable in a thread-local slot, then restores the previous one on exit.
 *
 * Generated code pattern:
 *
 *   // Effect vtable struct (generated once per effect type):
 *   typedef struct { nova_int (*next)(void* ctx); } NovaVtable_Counter;
 *
 *   // Thread-local current handler slot:
 *   __declspec(thread) NovaVtable_Counter* _nova_handler_Counter;
 *   __declspec(thread) void*               _nova_ctx_Counter;
 *
 *   // with Counter = h { body }  →
 *   NovaVtable_Counter* _prev_Counter = _nova_handler_Counter;
 *   void*               _prev_ctx     = _nova_ctx_Counter;
 *   _nova_handler_Counter = &h_vtable;
 *   _nova_ctx_Counter     = &h_state;
 *   { body }
 *   _nova_handler_Counter = _prev_Counter;
 *   _nova_ctx_Counter     = _prev_ctx;
 *
 *   // Counter.next()  →
 *   _nova_handler_Counter->next(_nova_ctx_Counter)
 */

/* ──────────────────────────────────────────────────────────────────
 * D63 runtime barrier: `forbid X { body }`.
 *
 * Registry 221.1 №1916. D63 promises TWO levels for `forbid`: a compile-time
 * check of the direct effects of every call in the body, AND a runtime
 * fail at the operation itself "even if the function was skipped by the
 * compile-time check". Before this block the second level did not exist:
 * codegen emitted the body as a plain block, so a call through a fn value,
 * a closure, a method on a value -- anything the syntactic checker cannot
 * see -- ran the forbidden effect unhindered.
 *
 * Representation: an immutable chain of frames, one node per (block, effect).
 * The chain's head lives in a thread-local slot that is REGISTERED AS EFFECT
 * STORAGE (`nova_register_effect_storage`), so it takes part in the per-fiber
 * snapshot for free: a fiber that suspends inside a `forbid` and resumes on
 * another worker still carries it, and a fiber spawned inside a `forbid`
 * inherits it (the node is immutable heap, the parent leaving its block does
 * not mutate what the child holds).
 *
 * Every effect dispatcher runs NOVA_FORBID_CHECK("E") before anything else --
 * in particular BEFORE the `#default_handler` lazy install, so a forbidden
 * effect with an ambient default is still refused. The check first drops the
 * frames that a non-local exit (a throw caught by an ancestor) has left
 * behind: liveness is judged by STACK DEPTH inside `nova_forbid_blocked`
 * (effects.c, never inlined -- its own frame is always deeper than any
 * frame of the caller), never in the dispatcher's own frame, which an
 * optimizer may merge with the frame that holds the token. Codegen restores
 * the head explicitly on every local exit (fall-through, `return`/`break`/
 * `continue`, a `with` landing), the prune here only covers the rest.
 * ────────────────────────────────────────────────────────────────── */
typedef struct NovaForbidFrame {
    struct NovaForbidFrame* parent;  /* head of the chain when this frame was entered */
    const void*             where;   /* a local of the C function that entered the block: depth marker */
    const char*             name;    /* forbidden effect, last path segment */
} NovaForbidFrame;

#ifdef _MSC_VER
extern __declspec(thread) void* _nova_forbid_top_tls;
#else
extern __thread void* _nova_forbid_top_tls;
#endif
/* Registry 221.1 №1986: same re-read rule as `_nova_handler_Fail`. */
static inline NOVA_NOINLINE void** nova_forbid_top_slot(void) {
    NOVA_SLOT_BARRIER();
    return &_nova_forbid_top_tls;
}
#define _nova_forbid_top (*(NovaForbidFrame**)nova_forbid_top_slot())

/* Enter: push one frame per forbidden effect onto `head`; returns the new head. */
void* nova_forbid_push(void* head, const void* where, const char* name);
/* 1 when `effect_name` (a bare `Fail` also covers every `Fail[E]`) is forbidden
 * in the current chain. Prunes frames left behind by a non-local exit first. */
int nova_forbid_blocked(const char* effect_name);
/* D63: panic "effect X is forbidden in current scope". Never returns. */
void nova_forbid_fail(const char* effect_name);

/* Compare the lowered effect identity; report the user-facing name. */
#define NOVA_FORBID_CHECK_NAMED(effect_key, display_name) do { \
    if (_nova_forbid_top != NULL && nova_forbid_blocked((effect_key))) { \
        nova_forbid_fail(display_name); \
    } \
} while (0)

#define NOVA_FORBID_CHECK(effect_name) NOVA_FORBID_CHECK_NAMED(effect_name, effect_name)

/* ---- Built-in `Fail` effect (D25 / D62 / D65) ----
 *
 * `throw expr` desugars to `Fail.fail(expr)`. Same dispatch path as any
 * other effect operation — D62: «Никакой отдельной логики для throw нет;
 * та же проверка, что для Db.query, Net.get, Time.now».
 *
 * Vtable layout matches the codegen-generated layout for user-defined
 * effects (emit_effect_type): first field is `void* ctx`, then one
 * function pointer per method. Each method takes `void* _ctx` as the
 * first parameter.
 *
 * Default handler: NULL → Nova_Fail_fail dispatcher falls back to
 * nova_throw (longjmp to nearest fail-frame; abort with message if none).
 *
 * User override: `with Fail = (msg) => handler_body { body }` — D31
 * single-op handler-lambda sugar. Works automatically because Fail is
 * a regular effect.
 *
 * Plan 20 Ф.8 (4): D65 правило 3 «re-throw skip current frame». Когда
 * `throw err` происходит ВНУТРИ handler-body, runtime должен dispatch'нуться
 * на OUTER handler (skip current — иначе infinite recursion). Поле `prev`
 * хранит outer handler на момент install'а — Nova_Fail_fail на время
 * invocation handler-body временно swap'ает _nova_handler_Fail = prev,
 * восстанавливает после. Codegen emit_with инициализирует vtable->prev
 * перед install'ом.
 */
typedef struct NovaVtable_Fail {
    void*                       ctx;
    nova_unit                  (*fail)(void* _ctx, nova_str msg);
    struct NovaVtable_Fail*      prev;          /* outer handler, для D65 re-throw */
    /* Plan 61 followup #1: pointer to with-block's NovaInterruptFrame —
     * для cross-effect throw. nova_interrupt в handler-arm body использует
     * этот frame вместо _nova_interrupt_top. NULL для legacy handlers что
     * не нуждаются. emit_with инициализирует через `vt->owner_iframe = &iframe`. */
    struct NovaInterruptFrame*   owner_iframe;
    /* #680: the fail-frame THIS with-block pushed. Shielded while the arm
     * runs, so the arm's own throw cannot land on it. Tail field, zeroed by
     * nova_alloc: an older snapshot with an older header leaves it NULL and
     * behaves exactly as before. */
    struct NovaFailFrame*        owner_fframe;
    /* Registry 221.1 №2065 (D65 rule 2): the error type this handler is
     * declared for -- `with Fail[E]` stamps the type id of E, a catch-all
     * `with Fail` / `Fail[any]` leaves it at NOVA_TID_NONE (nova_alloc
     * zeroes the vtable). The `prev` chain lists EVERY installed Fail
     * handler, innermost first, so it is the handler stack rule 2 walks;
     * `nova_fail_lookup` is that walk. Tail field, same discipline as
     * NovaFailFrame. */
    NovaTypeId                   handled_tid;
} NovaVtable_Fail;

#ifdef _MSC_VER
__declspec(thread) extern NovaVtable_Fail* _nova_handler_Fail_tls;
#else
extern __thread NovaVtable_Fail* _nova_handler_Fail_tls;
#endif
/* Registry 221.1 №1986: the slot is thread-scoped, the fiber is not. Every
 * access re-computes the address on the current thread through a noinline
 * call, so a fiber resumed on another worker cannot read the old thread's
 * slot (see nova_rt.h, "Effect-handler TLS slots"). */
static inline NOVA_NOINLINE NovaVtable_Fail** nova_handler_Fail_slot(void) {
    NOVA_SLOT_BARRIER();
    return &_nova_handler_Fail_tls;
}
#define _nova_handler_Fail (*nova_handler_Fail_slot())

/* D414/D441 (#2336): a child inherits the effect snapshot, but its
 * fail stack starts fresh. An inherited Fail must wait for the scope to
 * join, select the primary error and release its result. Compare addresses
 * only: the owner frame may be live on another fiber. Legacy handlers
 * without an owning frame retain their existing dispatch. */
static inline int nova_fail_owner_is_local(const NovaFailFrame* owner) {
    if (!owner) return 1;
    for (const NovaFailFrame* f = _nova_fail_top; f; f = f->prev) {
        if (f == owner) return 1;
        if (f->dispatch_boundary) return 0;
    }
    return 0;
}

/* Registry 221.1 №2065 (D65 rule 2, "Lookup при `throw expr`"): the handler
 * for a thrown value of type `tid`, chosen on the handler STACK, top down:
 * the first `with Fail[E]` whose E equals the type of the value, else the
 * first catch-all `with Fail` (== `Fail[any]`). A `Fail[X]` standing between
 * the throw and the matching handler is stepped over, never run -- it
 * "catches only `throw expr` where type-of(expr) == X" (D65, "Subtype-aware
 * lookup НЕ делается"). NULL when nothing on the stack takes the value.
 *
 * The walk is over the one `prev` chain every Fail binding installs into
 * (innermost first), so the answer depends on stack order alone, not on
 * which per-type slot a handler was mirrored into. A string throw asks with
 * NOVA_TID_nova_str: `with Fail[str]` is its exact match. */
static inline NovaVtable_Fail* nova_fail_lookup(NovaTypeId tid) {
    for (NovaVtable_Fail* n = _nova_handler_Fail; n; n = n->prev) {
        if (n->handled_tid == NOVA_TID_NONE || n->handled_tid == tid) {
            return nova_fail_owner_is_local(n->owner_fframe) ? n : NULL;
        }
    }
    return NULL;
}

/* Registry 221.1 №2065 (D65 rule 2): does the `with Fail[E]` that pushed
 * `f` take the error now stamped in `f`? A catch-all frame (fail_tid NONE)
 * takes everything. A typed frame takes a payload of its own type. A
 * `Fail[str]` frame takes a string throw: those never carry a type id
 * (Nova_Fail_fail -> nova_throw stamps USER with NOVA_TID_NONE). */
static inline int nova_fail_frame_accepts(const NovaFailFrame* f) {
    if (f->fail_tid == NOVA_TID_NONE) return 1;
    if (f->fail_arm_ran) return 1;
    if (f->fail_tid == f->error_user_type_id) return 1;
    if (f->fail_tid == NOVA_TID_nova_str) {
        return f->error_kind == NOVA_THROW_USER && f->error_user_type_id == NOVA_TID_NONE;
    }
    return 0;
}

/* Inline dispatch: Nova_Fail_fail(msg). Codegen emits this from
 * Stmt::Throw. With user handler installed → handler runs (e.g. records
 * the error in captured state), THEN we longjmp to the nearest fail-frame
 * — Fail-strict semantics (D65): fail() never resumes the caller.
 * Without handler → nova_throw directly (longjmp to fail-frame; abort
 * with message if no frame).
 *
 * Plan 20 Ф.8 (4): на время handler.fail invocation временно ставим
 * _nova_handler_Fail = current->prev — если в handler-body встретится
 * `throw err`, он dispatch'ится на outer handler (D65 правило 3).
 * Восстанавливаем после return. */
static inline nova_unit nova_fail_string_ex(nova_str msg, NovaErrorChain* suppressed) {
    NOVA_FORBID_CHECK("Fail");   /* D63 runtime barrier: `forbid Fail[E] { .. }` */
    /* Ф.4 #5: capture BEFORE dispatch — a handler that `interrupt`s never
     * returns to the `nova_throw(msg)` fallback below, so the stable snapshot
     * must be stamped here for the interrupt-unwound cleanup to recover it. */
    nova_last_error_set_ex(msg, NOVA_THROW_USER, NULL, NOVA_TID_NONE, suppressed);
    /* Plan 173 Ф.4 #6: cleanup-unwind bypasses handler dispatch (model B).
     * №2065: a string value goes to the handler for `str`, not to whatever
     * `with Fail[E]` happens to be innermost. */
    NovaVtable_Fail* hit = nova_in_cleanup_unwind() ? NULL
                                                    : nova_fail_lookup(NOVA_TID_nova_str);
    if (hit) {
        NovaVtable_Fail* current = hit;
        NovaInterruptFrame* saved_handler_iframe = _nova_current_handler_iframe;
        _nova_handler_Fail = current->prev;        /* swap для re-throw */
        /* Plan 61 followup #1: handler-arm `interrupt v` использует этот
         * slot вместо _nova_interrupt_top. Critical для cross-effect throw. */
        _nova_current_handler_iframe = current->owner_iframe;
        int shielded680 = current->owner_fframe && !current->owner_fframe->arm_shield;
        if (shielded680) { current->owner_fframe->arm_shield = 1; }  /* #680 */
        if (current->owner_fframe) current->owner_fframe->fail_arm_ran = 1;  /* №2065 */
        current->fail(current->ctx, msg);
        if (shielded680) { current->owner_fframe->arm_shield = 0; }  /* #680 */
        _nova_handler_Fail = current;              /* restore handler chain */
        _nova_current_handler_iframe = saved_handler_iframe;
        /* Handler returned — by D65 Fail-strict, fail() is `Never` from the
         * caller's perspective. Force unwind to the nearest fail-frame so
         * caller code after the throw doesn't execute. */
    }
    nova_throw_ex(msg, suppressed);
    return NOVA_UNIT;  /* unreachable */
}

static inline nova_unit Nova_Fail_fail(nova_str msg) {
    return nova_fail_string_ex(msg, NULL);
}

/* ---- Plan 61 Ф.2: Fail[any] typed erased path ---- *
 *
 * Параллельная инфраструктура к string-based Nova_Fail_fail/_nova_handler_Fail.
 *
 * vtable carries `void* err + NovaTypeId tid` instead of nova_str. Handler arm
 * для `with Fail = |e: any| ...` (без `[E]`, D65 правило 1) installs в этот
 * slot вместо string-slot.
 *
 * Dispatch precedence (для `throw expr` codegen):
 *   1. per-E typed slot (Plan 61 Ф.3 — будет добавлен следующей фазой)
 *   2. erased typed slot (`_nova_handler_Fail_any`) — этот файл
 *   3. legacy string slot (`_nova_handler_Fail`) — backward compat
 *   4. unwind через nova_throw_typed → longjmp на fail-frame.
 *
 * D65 правило 3 re-throw — тот же mechanism: `prev` link swap во время
 * handler-body invocation. */
typedef struct NovaVtable_Fail_any {
    void*                            ctx;
    nova_unit                       (*fail)(void* _ctx, void* err, NovaTypeId tid);
    struct NovaVtable_Fail_any*       prev;
    /* Plan 61 followup #1: same как у NovaVtable_Fail — для cross-effect
     * throw interrupt routing. */
    struct NovaInterruptFrame*        owner_iframe;
    struct NovaFailFrame*             owner_fframe;  /* #680, see NovaVtable_Fail */
} NovaVtable_Fail_any;

#ifdef _MSC_VER
__declspec(thread) extern NovaVtable_Fail_any* _nova_handler_Fail_any_tls;
#else
extern __thread NovaVtable_Fail_any* _nova_handler_Fail_any_tls;
#endif
/* Registry 221.1 №1986: same re-read rule as `_nova_handler_Fail`. */
static inline NOVA_NOINLINE NovaVtable_Fail_any** nova_handler_Fail_any_slot(void) {
    NOVA_SLOT_BARRIER();
    return &_nova_handler_Fail_any_tls;
}
#define _nova_handler_Fail_any (*nova_handler_Fail_any_slot())

/* Plan 61 Ф.2: typed throw — фолдит на правильный slot по dispatch
 * precedence. Codegen emits this для `throw expr` где expr type != nova_str
 * И outer context — generic Fail или Fail[any] (Fail[E] per-E пойдёт через
 * Ф.3 dispatcher). `payload` указывает на value (caller-allocated, обычно
 * heap-boxed на throw-site), `tid` — compile-time NOVA_TID_<E>, `msg_repr`
 * — fallback string-репрезентация для diagnostic и string-only handler. */
/* Plan 201: explicit-suppressed variant — см. nova_throw_ex. `nova_throw_typed`
 * (below) is the ordinary zero-suppressed call site used by every other
 * codegen site; `nova_rethrow_scope` (fibers.h) is the one caller with an
 * actual chain to carry. */
static inline nova_unit nova_throw_typed_ex(nova_str msg_repr,
                                             void* payload,
                                             NovaTypeId tid,
                                             NovaErrorChain* suppressed) {
    /* Plan 61 Ф.3 fix: set fail-frame payload ДО любого handler dispatch.
     * Handler arm (typed via fail_e_map) читает `e` через
     * _nova_fail_top->error_user_payload — payload должен быть доступен
     * к моменту invoke. Это OK даже без unwind: handler-arm body — это
     * inline fn-call с captured pointer to fail-frame top. */
    nova_last_error_set_ex(msg_repr, NOVA_THROW_USER_TYPED, payload, tid, suppressed);  /* Ф.4 #5 */
    if (_nova_fail_top) {
        _nova_fail_top->error_msg          = msg_repr;
        _nova_fail_top->error_kind         = NOVA_THROW_USER_TYPED;
        _nova_fail_top->error_reason_ptr   = NULL;
        _nova_fail_top->error_user_payload = payload;
        _nova_fail_top->error_user_type_id = tid;
        /* D414 §1: suppressed chain (NULL for plain typed throws) — carried
         * in the frame so it survives further rethrow-hops. */
        _nova_fail_top->error_suppressed   = suppressed;
    }
    /* #680: the head is stamped because a handler ARM reads its payload
     * back out of it. When a shield redirects the landing, the frame that
     * will actually CATCH is a different one, and leaving it unstamped is
     * how the arm's error reached the top with an empty message and exit 0.
     * With no shield up the two are the same frame and this writes nothing
     * new. */
    {
        NovaFailFrame* land680 = nova_fail_landing();
        if (land680 && land680 != _nova_fail_top) {
            land680->error_msg          = msg_repr;
            land680->error_kind         = NOVA_THROW_USER_TYPED;
            land680->error_reason_ptr   = NULL;
            land680->error_user_payload = payload;
            land680->error_user_type_id = tid;
            land680->error_suppressed   = suppressed;
        }
    }
    /* Step 2: erased typed slot.
     * Plan 173 Ф.4 #6: cleanup-unwind bypasses handler dispatch (model B). */
    if (_nova_handler_Fail_any && !nova_in_cleanup_unwind()
        && nova_fail_owner_is_local(_nova_handler_Fail_any->owner_fframe)) {
        NovaVtable_Fail_any* current = _nova_handler_Fail_any;
        NovaInterruptFrame* saved_iframe = _nova_current_handler_iframe;
        _nova_handler_Fail_any = current->prev;
        _nova_current_handler_iframe = current->owner_iframe;  /* Plan 61 fu#1 */
        int shielded680 = current->owner_fframe && !current->owner_fframe->arm_shield;
        if (shielded680) { current->owner_fframe->arm_shield = 1; }  /* #680 */
        current->fail(current->ctx, payload, tid);
        if (shielded680) { current->owner_fframe->arm_shield = 0; }  /* #680 */
        _nova_handler_Fail_any = current;
        _nova_current_handler_iframe = saved_iframe;
        /* Handler returned normally → Fail-strict (D65): force unwind. */
    }
    /* Step 3: the handler stack (D65 rule 2) — the handler for THIS type,
     * or the innermost catch-all. The arm может быть typed (читает payload
     * через fail-frame) или string-based (читает msg). Оба работают:
     * payload уже в frame (выше).
     * Registry 221.1 №2065: this used to take the chain HEAD whatever its
     * type, so an inner `with Fail[OtherError]` ran for a `TimeoutError`
     * on its way to the outer `with Fail[TimeoutError]`.
     * Plan 173 Ф.4 #6: cleanup-unwind bypasses handler dispatch (model B). */
    {
        NovaVtable_Fail* hit = nova_in_cleanup_unwind() ? NULL : nova_fail_lookup(tid);
        if (hit) {
            NovaVtable_Fail* current = hit;
            NovaInterruptFrame* saved_iframe = _nova_current_handler_iframe;
            _nova_handler_Fail = current->prev;
            _nova_current_handler_iframe = current->owner_iframe;  /* Plan 61 fu#1 */
            int shielded680s = current->owner_fframe && !current->owner_fframe->arm_shield;
            if (shielded680s) { current->owner_fframe->arm_shield = 1; }  /* #680 */
            if (current->owner_fframe) current->owner_fframe->fail_arm_ran = 1;  /* №2065 */
            current->fail(current->ctx, msg_repr);
            if (shielded680s) { current->owner_fframe->arm_shield = 0; }  /* #680 */
            _nova_handler_Fail = current;
            _nova_current_handler_iframe = saved_iframe;
        }
    }
    /* Step 4: unwind. fail-frame уже заполнен наверху. */
    NovaFailFrame* _nova_land680 = nova_fail_landing();  /* #680 */
    if (_nova_land680) {
        nova_fail_jump(_nova_land680);
    }
    /* No fail-frame at all — abort с diagnostic. */
    fflush(stdout);
    nova_report_emit(NOVA_THROW_USER_TYPED, "nova: unhandled typed Fail ", msg_repr,
                     nova_typeid_to_name(tid), NULL);  /* D462 */
    nova_exit_program_error();  /* №436: ошибка ПРОГРАММЫ — управляемый выход, не авария */
    return NOVA_UNIT;  /* unreachable */
}

static inline nova_unit nova_throw_typed(nova_str msg_repr,
                                          void* payload,
                                          NovaTypeId tid) {
    NOVA_FORBID_CHECK("Fail");   /* D63 runtime barrier */
    return nova_throw_typed_ex(msg_repr, payload, tid, NULL);
}

/* ---- Built-in `Time` effect (D11 / D14 / D62) ----
 *
 * Plan 175 Ф.2-v3 (снос рукописного Time-DISPATCH; struct-layout остаётся
 * единым источником, но по НЕОБХОДИМОСТИ — не по лени): диспатч-функции
 * (`Nova_Time_sleep`/`_now_unix_ms`/`_now_monotonic_ns`/`_local_offset_sec`)
 * и lazy `#default_handler`-install-once логика СНЕСЕНЫ отсюда/fibers.h —
 * `emit_effect_type` (emit_c.rs, ТОТ ЖЕ путь, что у user-эффектов) теперь
 * генерирует их постранично из схемы std/prelude/effects.nv `Time`.
 *
 * Сам typedef `NovaVtable_Time` НИЖЕ **остаётся hand-written** (единственное
 * узкое исключение, не архитектурная лазейка): nova_rt/channels.h
 * (`nova_chan_reader_close_after_ns` — `ChanReader.close_after` mock-time
 * path) и nova_rt/runtime.c (worker-thread TLS-registration при старте)
 * — HAND-WRITTEN C, не codegen — обращаются к `_nova_handler_Time->sleep(...)`
 * / `_nova_handler_Time->ctx` НАПРЯМУЮ по конкретным полям. Компилятору C
 * нужен ОДИН стабильный named-struct-тип, видимый ИМ (они компилируются РАЗ,
 * как часть nova_rt-архива, НЕ per-CU) — anonymous struct, который
 * генерирует `emit_effect_type` внутри КАЖДОГО user-CU, для этой цели не
 * подходит (typedef-redefinition конфликт + channels.h всё равно не видит
 * per-CU generated тип). Поэтому `emit_effect_type` для `name == "Time"`
 * ПРОПУСКАЕТ шаги 1 (struct) и 2 (TLS slot decl) — они здесь — и эмитит
 * ТОЛЬКО шаг 3 (dispatch-функции, generic, как всегда).
 *
 * `#default_handler(Time)` переехал В std/prelude/effects.nv (`time_default`,
 * сразу после декларации `Time`) — prelude auto-import'ится в КАЖДЫЙ CU
 * (`is_prelude_self_module`), значит ambient real-clock fallback (Time
 * работает без `with`/explicit import, как раньше) — теперь ОБЫЧНЫЙ
 * ВСЕГДА-присутствующий `.nv` default handler, не второй хардкод-C-путь.
 * Его тело зовёт те же тонкие `extern "C"` примитивы, что раньше
 * (`time_wall_unix_ms`/`time_monotonic_ns`/`time_local_offset_sec`/
 * `time_sleep_ms`, определены в fibers.h) — единственный
 * оставшийся Time-related C (§3: не хардкод-зеркало .nv-схемы, а тонкий
 * extern-примитив, вызываемый из .nv).
 *
 * `now_ms`/`now_ns` handler-extension слоты (Plan 48 Ф.5 legacy) — RETIRED,
 * никогда не были в `.nv`-схеме, поэтому в generic vtable для них места
 * нет; ни один handler-литерал их больше не объявляет (подтверждено —
 * std/testing/handlers/core_test.nv).
 *
 * Plan 175 Ф.3 (D316, typed retype): `.nv`-СХЕМА теперь typed
 * (`sleep(Duration)->()` / `now()->Timestamp` / `now_monotonic()->
 * Monotonic` / `local_offset_sec()->int`) — единица времени в ТИПЕ, не в
 * имени опа. Слоты НИЖЕ остаются raw-int64-WIRE (переименованы под новые
 * op-имена: `now_unix_ms`→`now`, `now_monotonic_ns`→`now_monotonic`) —
 * этот hand-written struct не может называть per-CU `NovaValue_Duration`/
 * `Timestamp`/`Monotonic` (та же compiled-once-vs-per-CU причина, что
 * блокирует полный "снос" struct'а самого, см. выше). Codegen marshals на
 * границе: `Nova_Time_sleep(NovaValue_Duration d)` (generated dispatch fn,
 * ЗНАЕТ полный тип Duration) extracts `d.nanos` перед вызовом
 * `_nova_handler_Time->sleep(ctx, nanos)`; `Nova_Time_now()` wraps the raw
 * `int64_t` return back into `NovaValue_Timestamp{.nanos=...}`. Handler-
 * literal install (`emit_handler_lit`) does the mirror-image marshalling:
 * user's typed op-body fn (`(void*, NovaValue_Duration)`) gets wrapped in
 * a thin raw-wire thunk (`(void*, int64_t)`) before being stored into
 * `vt->sleep`. See emit_c.rs `emit_effect_type`/`emit_handler_lit`
 * Time-specific branches — this IS the exact class of hand-written-C
 * escape-hatch `Nova_Mutex_method_lock_for` already uses for a `Duration`
 * TIMEOUT param (nova_rt/sync_primitives.h: `void* timeout` + "first field
 * int64_t nanos" contract) — same ABI-identity trick, applied
 * systematically for Time's 3 clock-typed ops. */
typedef struct {
    void*     ctx;
    nova_unit (*sleep)(void* _ctx, int64_t nanos);
    int64_t   (*now)(void* _ctx);            /* Unix epoch nanoseconds */
    int64_t   (*now_monotonic)(void* _ctx);  /* monotonic nanoseconds */
    nova_int  (*local_offset_sec)(void* _ctx);
} NovaVtable_Time;

#ifdef _MSC_VER
__declspec(thread) extern NovaVtable_Time* _nova_handler_Time_tls;
#else
extern __thread NovaVtable_Time* _nova_handler_Time_tls;
#endif
/* Registry 221.1 №1986: same re-read rule as `_nova_handler_Fail`. */
static inline NOVA_NOINLINE NovaVtable_Time** nova_handler_Time_slot(void) {
    NOVA_SLOT_BARRIER();
    return &_nova_handler_Time_tls;
}
#define _nova_handler_Time (*nova_handler_Time_slot())

/* ──────────────────────────────────────────────────────────────────
 * Plan 110.9.3 V1.1 [M-110.9.3-register-finalizer-lifo]:
 * Application register_finalizer LIFO stack runtime.
 * ──────────────────────────────────────────────────────────────────
 *
 * Per-`with Application = handler { body }` block stack of fn pointers.
 * Registered via `nova_app_register_finalizer(fn)`; fired LIFO at block
 * exit (both normal completion AND throw path).
 *
 * D195 R2 (test isolation): finalizer registry NOT inherited across
 * nested Application handlers — each `with Application = ...` block
 * gets fresh stack, previous TLS pointer saved + restored on exit.
 *
 * D195 R8: abort/SIGKILL не fires finalizers (OS limitation).
 *
 * Codegen integration: `with Application = handler { body }` emits
 * prologue (save+init TLS) + body + epilogue (fire+restore TLS) — both
 * normal AND throw path fire the stack. See emit_with в emit_c.rs.
 */

/* Store closure form (fn + env) для compatibility с Nova fn types,
 * которые wrapped в NovaClosBase {fn, env}. Free fns get env=NULL. */
typedef struct NovaFinalizer {
    void* fn;   /* nova_unit (*)(void* env) — closure entry */
    void* env;  /* captured environment (NULL для free fns) */
    struct NovaFinalizer* prev;
} NovaFinalizer;

typedef struct {
    NovaFinalizer* top;  /* LIFO list head — push prepends, fire walks. */
} NovaFinalizerStack;

#ifdef _MSC_VER
__declspec(thread) extern NovaFinalizerStack* _nova_active_finalizer_stack_tls;
#else
extern __thread NovaFinalizerStack* _nova_active_finalizer_stack_tls;
#endif
/* Registry 221.1 №1988 (class): fiber-scoped slot, re-read per access. */
static inline NOVA_NOINLINE NovaFinalizerStack** nova_active_finalizer_stack_slot(void) {
    NOVA_SLOT_BARRIER();
    return &_nova_active_finalizer_stack_tls;
}
#define _nova_active_finalizer_stack (*nova_active_finalizer_stack_slot())

/* Push closure (fn + env) onto active stack. No-op if no active stack
 * or fn==NULL. */
static inline void nova_finalizer_push(NovaFinalizerStack* s, void* fn, void* env) {
    if (!s || !fn) return;
    NovaFinalizer* node = (NovaFinalizer*)nova_alloc(sizeof(NovaFinalizer));
    node->fn = fn;
    node->env = env;
    node->prev = s->top;
    s->top = node;
}

/* Fire all finalizers LIFO. Stack drained — re-firing safe (no-op).
 * Throws from finalizers propagate up через current fail-frame — caller
 * must wrap if needed. */
static inline void nova_finalizer_fire_lifo(NovaFinalizerStack* s) {
    if (!s) return;
    NovaFinalizer* cur = s->top;
    s->top = NULL;
    while (cur) {
        NovaFinalizer* next = cur->prev;
        if (cur->fn) {
            ((nova_unit (*)(void*))cur->fn)(cur->env);
        }
        cur = next;
    }
}

/* ---- Per-fiber handler scoping (D-handler-scope) ---- *
 *
 * Все `_nova_handler_X` — `__declspec(thread)` глобалы, по факту делящиеся
 * между fiber'ами на одном OS-thread (D71 single-threaded cooperative).
 * Если fiber A делает `with X = ...`, yield'ит, а fiber B перезаписывает
 * глобал, A после resume увидит handler от B — undefined behavior.
 *
 * Решение: handler-storage registry + per-fiber snapshot.
 *
 * Каждый `_nova_handler_X` (как Fail, Time, и user-defined) **регистрируется**
 * через nova_register_effect_storage(&_nova_handler_X) при инициализации
 * программы. Получается список адресов всех handler-pointers (TLS-адресов).
 *
 * При `nova_supervised_step` (resume fiber'а из scheduler'а):
 *   1. Save current globals in `prev_snapshot` (на стеке scheduler'а).
 *   2. Restore fiber's saved snapshot in globals (если fiber suspended).
 *   3. mco_resume.
 *   4. После return: save globals back в fiber's snapshot.
 *   5. Restore prev_snapshot in globals.
 *
 * Размер таблицы (Plan 174.4): compile-time N — точное число зарегистрированных
 * эффектов (built-in Fail/Time/Mem + user-defined; источник — реестр
 * `effect_schemas` в codegen). Механизм проброса N (ФАКТИЧЕСКИЙ, НЕ `#define` в
 * теле `.c`): генерируемый `.c` эмитит на строке 1 comment-МАРКЕР вида
 * `nova-effect-count: N` (в C-комментарии); build-слой
 * (`test_runner.rs::effect_count_define_arg`)
 * читает N из маркера и передаёт `-DNOVA_MAX_EFFECT_STORAGES=N` (`/D` для MSVC) на
 * ВЕСЬ cc-вызов — во все translation units разом. Почему НЕ `#define` внутри самого
 * `.c`: генерируемый TU и рантайм-TU (`effects.c`/`runtime.c`/`fibers.c`)
 * компилируются как ОТДЕЛЬНЫЕ TU в одном cc-вызове; `#define` только в `.c` дал бы
 * `NovaEffectRegistry`/`NovaEffectSnapshot` РАЗНОГО размера в разных TU → OOB-запись
 * в TLS-registry → segfault. `-D` на весь вызов держит размер массива идентичным во
 * всех TU (ABI-uniformity). Значение 32 ниже (`#ifndef`) — только fallback для
 * hand-written / bootstrap-хедеров, собираемых без маркера. Так silent-drop 33-го
 * эффекта (наследование handler'а через фиберы) больше невозможен, а per-fiber
 * snapshot занимает ровно N указателей, не фикс-256B.
 */

#ifndef NOVA_MAX_EFFECT_STORAGES
#define NOVA_MAX_EFFECT_STORAGES 32
#endif

typedef struct {
    void** slots[NOVA_MAX_EFFECT_STORAGES];   /* registered TLS addresses */
    int    count;
} NovaEffectRegistry;

/* Plan 83.10.4 Ф.3 [M-83.10.1-per-fiber-handler-tls-race]: TLS registry.
 * Каждый поток (main + workers) имеет свою копию для хранения своих
 * TLS-адресов handler'ов. Zero-initialized при старте каждого потока. */
#ifdef _MSC_VER
extern __declspec(thread) NovaEffectRegistry _nova_effect_registry;
#else
extern __thread NovaEffectRegistry _nova_effect_registry;
#endif

/* 221.1 №1857: THE HANDLER SLOTS OF EVERY THREAD ARE GC ROOTS. A `_nova_handler_X`
 * slot is thread-local, and Boehm does not scan TLS (GC_set_no_dls(1); Windows
 * TLS blocks for every thread, Linux the main thread's -- see №1420 in
 * alloc_boehm.c). A handler installed by `with X = h { .. }` used to be kept alive
 * only by a "GC root pin" local the codegen emits next to the TLS store; that local
 * is never read again, so an optimizing build (-O2/-O3) drops it, and a collection
 * inside the block freed the live handler: the next `X.op()` dispatch jumped
 * through a reused vtable -- "fiber stack overflow in slot 0 (access violation in
 * fiber arena)" on the first file call of a release binary, at a path length that
 * only moved WHEN the collection came. The class fix is here, not in the pin: each
 * thread publishes its registry on its first registration, and the GC
 * push_other_roots callbacks (fiber_arena.c, fiber_arena_win.c) push every
 * registered slot's current value -- whichever path stored it (`with`, snapshot
 * restore, a default handler, a per-E adapter vtable).
 *
 * nova_effect_roots_publish -- once per thread, from nova_register_effect_storage.
 * nova_effect_roots_retract -- a thread that published, before it exits (its TLS
 *                              block dies with it; the callback must not read it).
 * nova_effect_roots_push    -- mark phase, world stopped: `push(lo, hi)` for each
 *                              registered slot of each live thread.
 * nova_effect_register_root -- records an extra GC-only slot of this thread.
 *                              Registry 221.1 №1987 (class): the per-E
 *                              `_nova_handler_Fail_<E>` slots are NOW registered
 *                              as effect storage in `_nova_register_all_effects_`
 *                              (per-thread registry, deterministic order), so they
 *                              are GC roots AND part of the per-fiber snapshot;
 *                              codegen no longer calls this for them. The API is
 *                              kept for a slot that must be GC-scanned without
 *                              joining the snapshot. Idempotent per (thread, slot). */
void nova_effect_roots_publish(void);
void nova_effect_roots_retract(void);
void nova_effect_roots_push(void (*push)(void* lo, void* hi));
void nova_effect_register_root(void** slot_addr);

/* Plan 83.10.4 Ф.3: function pointer set by generated nova_fn_main to
 * register all effects for any thread. Null until nova_fn_main runs.
 * Worker threads call this at startup to populate their TLS registry. */
extern void (*_nova_register_effects_fn)(void);

/* Plan 221.1 №108 (2026-07-25, integrator gate-red followup): the `mco_coro*`
 * of the main-body fiber (`_nova_main_fiber_entry`, emit_c.rs), set at its
 * own entry and cleared at its own exit. `void*` (not `mco_coro*`) so this
 * header doesn't need to see minicoro.h — cast at both write (fibers.h-
 * generated entry fn, which DOES see mco_coro) and read (`nova_interrupt`/
 * `nova_interrupt_ptr` below, effects.c, which includes minicoro.h) sites.
 *
 * WHY this exists: `nova_interrupt`'s cross-effect handler-arm routing
 * fast-path (D61 Plan 61 followup #1, below) used to gate on `!mco_running()`
 * as a proxy for "definitely same-stack, no cross-fiber-boundary risk" — a
 * proxy that was CORRECT back when top-level main-flow ran on a raw C thread
 * (never a coroutine). Plan 221.1 №108 made main-body itself a genuine
 * `mco` fiber (D92 Правило 6 ретракция — see 06-concurrency.md), so
 * `!mco_running()` is now ALWAYS false even for plain top-level code with NO
 * `spawn`/`supervised`/fiber-boundary anywhere in sight — the proxy stopped
 * matching the property it was standing in for. `mco_running() ==
 * _nova_main_fiber_co` restores exactly that original property: true only
 * while the ROOT main-fiber itself is the currently-resumed coroutine (never
 * true while a genuinely-spawned child fiber — which CAN have a real
 * cross-stack owner-iframe — is running, since `mco_running()` always
 * reflects the ACTUAL currently-active coroutine, nested resumes included). */
extern void* _nova_main_fiber_co;

/* Регистрация handler-storage. Idempotent (по адресу). Вызывается из
 * codegen'а при первом использовании эффекта (или статически перед main). */
static inline void nova_register_effect_storage(void** slot_addr) {
    for (int i = 0; i < _nova_effect_registry.count; i++) {
        if (_nova_effect_registry.slots[i] == slot_addr) return;
    }
    /* Plan 174.4: NOVA_MAX_EFFECT_STORAGES = точный compile-time N (число
     * distinct-эффектов из реестра codegen'а). Переполнение теперь означает
     * баг codegen'а (define не покрыл фактическое число эффектов), а не
     * нормальный путь → hard-fail с диагностикой вместо прежнего молчаливого
     * дропа, который ронял наследование handler'а через фиберы. */
    if (_nova_effect_registry.count >= NOVA_MAX_EFFECT_STORAGES) {
        fprintf(stderr,
            "nova: effect-registry overflow (count=%d, max=%d) — codegen bug: "
            "NOVA_MAX_EFFECT_STORAGES не покрывает число зарегистрированных эффектов\n",
            _nova_effect_registry.count, NOVA_MAX_EFFECT_STORAGES);
        abort();
    }
    if (_nova_effect_registry.count == 0) nova_effect_roots_publish();   /* №1857 */
    /* №1857: the slot before the count -- a collection that stops this thread
     * between the two reads only slots that are already written. */
    _nova_effect_registry.slots[_nova_effect_registry.count] = slot_addr;
    __atomic_store_n(&_nova_effect_registry.count, _nova_effect_registry.count + 1,
                     __ATOMIC_RELEASE);
}

/* Snapshot — массив значений pointer-ов. Размер фиксированный, индексы
 * совпадают с registry.slots. Хранится per-fiber. */
typedef struct {
    void* values[NOVA_MAX_EFFECT_STORAGES];
} NovaEffectSnapshot;

/* Save current TLS values → snapshot. */
static inline void nova_effect_snapshot_save(NovaEffectSnapshot* snap) {
    for (int i = 0; i < _nova_effect_registry.count; i++) {
        snap->values[i] = *_nova_effect_registry.slots[i];
    }
}

/* Restore snapshot → TLS. */
static inline void nova_effect_snapshot_restore(const NovaEffectSnapshot* snap) {
    for (int i = 0; i < _nova_effect_registry.count; i++) {
        *_nova_effect_registry.slots[i] = snap->values[i];
    }
}


/* `Nova_Mem_alloc_count`/`_free_count`/`_live`/`_reset` REMOVED (D76 amend,
 * [M-mem-effect-demote-to-namespace], 2026-08-01): `Mem` is no longer an
 * effect (no vtable, no per-fiber handler-slot dispatch — it never had
 * either), so these hand-written direct-C-dispatch wrappers are dead.
 * `Mem.alloc_count()`/etc. (std/prelude/effects.nv) now compile to ordinary
 * generated static-method C functions (`Nova_Mem_static_alloc_count` etc.)
 * that call `nova_gc_alloc_count`/`nova_gc_free_count`/`nova_gc_live_count`/
 * `nova_gc_reset_stats` (declared in `alloc.h`) directly — no runtime-header
 * wrapper needed. */

#endif /* NOVA_RT_EFFECTS_H */
