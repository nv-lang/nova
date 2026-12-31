// SPDX-License-Identifier: MIT OR Apache-2.0
/* Plan 83.11 Ф.2: Driver scaffolding. Lifecycle + job queue + main loop.
 *
 * Vela — M:N-движок конкурентности Nova; этот файл — I/O-драйвер (libuv
 * job-queue). Бренд-имя рантайма — docs/dev/naming-conventions.md §1.2, план 224
 * (идентификаторы/ABI не переименованы).
 *
 * NO logic yet — jobs are stubbed (logged but not processed). Ф.3 migrates
 * Time.sleep to use ARM_SLEEP/CANCEL_SCOPE jobs. Ф.4 adds blocking. Etc.
 *
 * Tokio reference: tokio/src/runtime/driver.rs */

#include "env_read.h"
#include "nova_rt.h"   /* full chain — needs NovaSleepState fields + nova_goready */
#include "timer_start.h"
#include "driver.h"
#include "driver_win_timer.h"
#include "runtime.h"   /* nova_runtime_signal_main if needed */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifndef _WIN32
#include <signal.h>  /* №664: SIG_IGN для SIGPIPE в nova_driver_init */
#endif

#ifdef NOVA_GC_BOEHM
#include <gc.h>
#endif

NovaDriver _nova_driver = {0};

/* [221.1 #2046] driver-global list of armed sleeps for the overdue-timer
 * watchdog — same insert/unlink funnel as the per-scope armed list,
 * driver-thread only, no locks. Defined next to _nova_driver so both the
 * watchdog (below) and the arm/unlink helpers see it. */
static NovaSleepState* _nova_driver_wd_head = NULL;

/* The publication half of the driver sleep's wake: CLOSED is what the
 * sleeper's park predicate reads. */
static void _nova_sleep_publish_closed(void* ctx) {
    __atomic_store_n(&((NovaSleepState*)ctx)->stage, NOVA_SLEEP_DRV_CLOSED, __ATOMIC_SEQ_CST);
}


/* [221.1 №TBD, wait rule В7] The driver's sleep rule (mn-coding-conventions
 * §16; the shape of Go's wakep / nmspinning). The driver thread sleeps in
 * uv_run(UV_RUN_ONCE); jobs arrive from any worker. One wake site per
 * driver (_nova_driver_wake), and it signals only a driver that sleeps.
 *
 * Two words of state, one owner operation each:
 *   inflight -- jobs enqueued and not yet taken by the driver. Written only
 *              under jobs.mu: +1 per submission, -= n per take.
 *   asleep   -- the driver's declaration "I will not re-read the queue
 *              until I am woken or my loop turns". Published by the driver
 *              in the same critical section as its take.
 *
 *   worker (nova_driver_submit_job, under jobs.mu):   enqueue, inflight++;
 *     if asleep and this submission is the FIRST of a new batch
 *     (inflight == 1): no signal is owed yet -- one uv_async_send after the
 *     unlock. inflight > 1 means a signal for this batch is already owed
 *     (or the batch is already taken with the driver awake): nothing is sent.
 *   driver (top of its loop, under jobs.mu):         take the whole queue,
 *     inflight -= taken, asleep = 1; unlock. The declaration and the re-read
 *     of the source are ONE critical section, so a job enqueued before the
 *     declaration is taken with it, and a job enqueued after it finds
 *     asleep == 1 and inflight == 1 (the take zeroed it) and sends.
 *   inflight is read only by the side that has to decide: the worker under
 *     the lock, as "is a signal owed", and the driver as the batch it took.
 *
 * Why a job is never lost: the take and the declaration are atomic with
 * respect to the submission. Either the submission's increment lands before
 * the take -- the job is in the batch; or after it -- the submission sees
 * asleep == 1 and inflight == 1 and sends. A signal that arrives late (the
 * driver took its batch first) costs one empty async callback.
 *
 * Why N submissions are one signal: while the batch is owed, inflight > 1
 * for every submission after the first. While the driver is awake and no
 * batch is owed, asleep == 0 (it is set only by a take) or inflight == 0
 * after the take: the next submission is "first of a new batch" again and
 * sends once. Nothing is sent per job. */
static nova_atomic_int _nova_driver_asleep;       /* 1: the driver declared its sleep */
static int32_t         _nova_driver_inflight;     /* jobs enqueued, not yet taken; under jobs.mu */

/* The ONE wake site of the driver thread (wait rule В7). Call with jobs.mu
 * NOT held, after the caller found a signal owed under it. */
/* The Windows timer waiter uses the same door for elapsed poll deadlines.
 * It carries no job and never runs the loop or a timer callback. */
static void _nova_driver_wake(void) {
    (void)uv_async_send(&_nova_driver.job_async);
}

/* Test door of the driver's sleep rule (Rule V7), armed by
 * NOVA_TEST_DRIVER_SLEEP_DOOR=1. It plays the one interleaving the rule
 * exists for, without hoping for a rare race: the driver has ALREADY taken
 * an empty batch (its sleep is declared, the source was re-read) and a job
 * is published BEFORE the driver blocks. Armed, the driver stops there
 * once -- at its first empty take after it processed a batch, taken when no
 * sleep timer is armed (holding the driver with an armed timer would strand
 * that timer: nobody else runs the loop) -- until a job is pending
 * (inflight > 0 under jobs.mu; bounded -- NOVA_DRIVER_SLEEP_DOOR_MAX_POLLS
 * 1 ms sleeps, then the door gives up and reports nothing), and only then
 * blocks in uv_run(UV_RUN_ONCE). The submission found the driver declared
 * asleep, so the rule owes it a signal for exactly that block: a sleep that
 * returns for the signal costs about the sleep asked; without the signal
 * the job waits for the 1 s watchdog tick.
 *
 * "After a batch" is marked in the take itself (most batches are drained by
 * the async callback inside uv_run, not by the main loop): a take with no
 * batch taken yet has inflight == 0, the
 * first job is "first of a new batch" by construction, and a counter the
 * take never returns could not be seen. One shot; inert unless the knob is
 * set. */
#define NOVA_DRIVER_SLEEP_DOOR_MAX_POLLS 5000
static nova_atomic_int _nova_driver_door_armed;
static nova_atomic_int _nova_driver_door_claimed;
static bool              _nova_driver_door_after_batch; /* driver thread only */
static void _nova_driver_door_env_init(void) {
    char e = nova_env_first("NOVA_TEST_DRIVER_SLEEP_DOOR");
    if (e == '1') nova_aint_store(&_nova_driver_door_armed, 1);
}
/* The window itself, called by the driver right before its block, after a
 * take that took nothing. Returns true when the door played. */
static bool _nova_driver_sleep_door_play(void) {
    if (!nova_aint_load(&_nova_driver_door_armed)) return false;
    if (!_nova_driver_door_after_batch) return false;
    /* A sleep timer is armed: holding the driver here would strand it. The
     * list mirrors the armed timers exactly (_nova_driver_arm_list_unlink
     * is the one exit of every armed timer). Not this take. */
    if (_nova_driver_wd_head) return false;
    if (!nova_aint_cas(&_nova_driver_door_claimed, &(int32_t){0}, 1)) return false;
    for (int polls = 0; polls < NOVA_DRIVER_SLEEP_DOOR_MAX_POLLS; polls++) {
        nova_mutex_lock(&_nova_driver.jobs.mu);
        int32_t inflight = _nova_driver_inflight;
        nova_mutex_unlock(&_nova_driver.jobs.mu);
        if (inflight > 0) {
            fprintf(stderr, "nova: driver sleep door: a job was published after the "
                            "sleep declaration, before the block\n");
            fflush(stderr);
            return true;
        }
        uv_sleep(1);
    }
    fprintf(stderr, "nova: driver sleep door: no job was published while the driver "
                    "was held (5 s) — the fixture did not exercise the rule\n");
    fflush(stderr);
    return false;
}

/* ── Forward declarations (file-private) ─────────────────────────── */
static void _nova_driver_main(void* arg);
static void _nova_driver_job_async_cb(uv_async_t* h);
static void _nova_driver_shutdown_async_cb(uv_async_t* h);
static int  _nova_driver_drain_jobs(void);
static NovaDriverJob* _nova_driver_take_jobs(void);
static int  _nova_driver_process_batch(NovaDriverJob* batch);
static void _nova_driver_process_job(NovaDriverJob* job);
static void _nova_driver_overdue_timer_watch(void);
static void _nova_driver_watchdog_tick_cb(uv_timer_t* h);

/* ── Public API ──────────────────────────────────────────────────── */

void nova_driver_init(void) {
    /* Idempotent guard. */
    if (nova_abool_load(&_nova_driver.started)) return;

    /* №664 (носитель №662, 2026-08-15): SIGPIPE игнорируется ДО первого
     * сетевого write [INV-GUARD: check-rt-sigpipe-ign.sh] — и дверь именно
     * ЗДЕСЬ, а не в
     * nova_runtime_init (тот — явный тюнер runtime.init(), обычный бинарь
     * его не зовёт; проверено мостом: SIG_IGN в runtime_init смерть НЕ
     * снял, exit=141 остался). Vendored libuv на Linux пишет голым
     * write()/writev() (MSG_NOSIGNAL нет, SO_NOSIGPIPE — BSD/macOS,
     * libuv/src/unix/core.c:532), его документация прямо требует SIG_IGN от
     * приложения (libuv/docs/src/guide/filesystem.rst:270). Без него ЛЮБАЯ
     * гонка «peer закрылся → мы пишем» убивает процесс сигналом 13 без core
     * и без сообщения — поймано gdb: uv__stream_io доливал отложенную
     * очередь в мёртвый upstream, write → EPIPE → SIGPIPE (реестр №662,
     * 10/10 на 2 ядрах). С SIG_IGN write возвращает EPIPE и стрим отдаёт
     * честную ошибку вместо тихой смерти процесса. */
#ifndef _WIN32
    signal(SIGPIPE, SIG_IGN);
#endif

    _nova_driver_door_env_init();

    /* Init job queue. */
    nova_mutex_init(&_nova_driver.jobs.mu);
    _nova_driver.jobs.head = NULL;
    _nova_driver.jobs.tail = NULL;

    nova_abool_init(&_nova_driver.stop, false);

    /* Init UV loop. */
    int rc = uv_loop_init(&_nova_driver.loop);
    if (rc != 0) {
        fprintf(stderr, "nova: driver uv_loop_init failed: %s\n", uv_strerror(rc));
        abort();
    }

    /* Init async handles BEFORE thread creation — thread will call uv_run
     * which requires handles to exist. */
    rc = uv_async_init(&_nova_driver.loop, &_nova_driver.job_async,
                      _nova_driver_job_async_cb);
    if (rc != 0) {
        fprintf(stderr, "nova: driver job_async init failed: %s\n", uv_strerror(rc));
        abort();
    }
    rc = uv_async_init(&_nova_driver.loop, &_nova_driver.shutdown_async,
                      _nova_driver_shutdown_async_cb);
    if (rc != 0) {
        fprintf(stderr, "nova: driver shutdown_async init failed: %s\n", uv_strerror(rc));
        abort();
    }

    /* [221.1 #2049] overdue-timer watchdog tick. The watch used to run once
     * per main-loop iteration — but a driver asleep in poll runs no
     * iterations, so the one state the watch exists for was exactly the one
     * it could not observe (placement defect found on the conserved #2046
     * carrier). A repeating 1 s timer fixes the placement AND self-heals the
     * class: the tick wakes the poll at least once a second, so even a lost
     * poll-deadline is bounded to ~1 s. Started here, before the driver
     * thread exists — single-threaded, no loop-affinity race. */
    rc = uv_timer_init(&_nova_driver.loop, &_nova_driver.watchdog_timer);
    if (rc != 0) {
        fprintf(stderr, "nova: driver watchdog_timer init failed: %s\n", uv_strerror(rc));
        abort();
    }
    rc = uv_timer_start(&_nova_driver.watchdog_timer,
                        _nova_driver_watchdog_tick_cb, 1000, 1000);
    if (rc != 0) {
        fprintf(stderr, "nova: driver watchdog_timer start failed: %s\n", uv_strerror(rc));
        abort();
    }

    /* Mark started BEFORE thread spawn — thread checks this to bail early
     * if shutdown raced init (shouldn't happen but defensive). */
    nova_abool_store(&_nova_driver.started, true);

    /* Spawn driver thread. */
    rc = uv_thread_create(&_nova_driver.thread, _nova_driver_main, NULL);
    if (rc != 0) {
        fprintf(stderr, "nova: driver uv_thread_create failed: %s\n", uv_strerror(rc));
        abort();
    }
}

void nova_driver_shutdown(void) {
    if (!nova_abool_load(&_nova_driver.started)) return;

    /* Signal stop flag — driver loop checks между iterations. */
    nova_abool_store(&_nova_driver.stop, true);

    /* Wake the driver from uv_run so that it sees the flag: through the one
     * wake site. Unconditionally: the stop flag is not a queued job, the
     * stop is one-shot, and a stop that is not seen is a hang. */
    _nova_driver_wake();

    /* Wait for driver thread to finish. */
    uv_thread_join(&_nova_driver.thread);

    /* Drain any leftover jobs (workers may have submitted after stop signal
     * but before async fired — race; we leak those jobs at shutdown which
     * is acceptable). */
    nova_mutex_lock(&_nova_driver.jobs.mu);
    NovaDriverJob* head = _nova_driver.jobs.head;
    _nova_driver.jobs.head = NULL;
    _nova_driver.jobs.tail = NULL;
    nova_mutex_unlock(&_nova_driver.jobs.mu);
    /* Memory leak on shutdown — jobs allocated via nova_alloc (Boehm GC) или
     * malloc; either way OS reclaims at exit. Not worth careful cleanup. */
    (void)head;

    nova_mutex_destroy(&_nova_driver.jobs.mu);
    /* Loop closure handled in _nova_driver_main shutdown sequence. */

    nova_abool_store(&_nova_driver.started, false);
}

bool nova_driver_is_started(void) {
    return nova_abool_load(&_nova_driver.started) &&
           !nova_abool_load(&_nova_driver.stop);
}

int nova_driver_submit_job(NovaDriverJob* job) {
    if (!nova_abool_load(&_nova_driver.started)) return -1;
    if (nova_abool_load(&_nova_driver.stop))     return -1;
    if (!job) return -1;

    nova_mutex_lock(&_nova_driver.jobs.mu);
    job->next = NULL;
    if (_nova_driver.jobs.tail) {
        _nova_driver.jobs.tail->next = job;
    } else {
        _nova_driver.jobs.head = job;
    }
    _nova_driver.jobs.tail = job;
    _nova_driver_inflight++;
    /* The source is published. The signal is owed to a declared-asleep driver
     * by the FIRST job of a batch only (wait rule В7, see the state above):
     * the take zeroed inflight, so 1 here means "nobody was told yet". */
    bool wake = __atomic_load_n(&_nova_driver_asleep, __ATOMIC_SEQ_CST) != 0 &&
                _nova_driver_inflight == 1;
    nova_mutex_unlock(&_nova_driver.jobs.mu);
    if (wake) _nova_driver_wake();
    return 0;
}

/* ── Driver thread main ──────────────────────────────────────────── */

static void _nova_driver_main(void* arg) {
    (void)arg;

#ifdef NOVA_GC_BOEHM
    /* Register driver thread с Boehm. Driver code itself doesn't touch GC
     * heap directly, BUT processed jobs may transitively (e.g., wake worker
     * fiber whose context is GC-allocated). Safer to register. */
    /* [M-gc-thread-register-duplicate-unregister]: wrapper remembers
     * per-thread whether registration was explicit (GC_SUCCESS); the
     * old unconditional unregister at driver exit corrupted the
     * collector's thread table when register reported GC_DUPLICATE. */
    (void)nova_gc_register_my_thread();
#endif
#if NOVA_FIBER_ARENA_ENABLED
    /* [M-mn-spawnctx-corruption-cancel-wake]: native-стек драйвера в реестр
     * GC push_other_roots-колбэка (POSIX; Windows/non-Boehm — no-op). */
    nova_fiber_arena_register_native_stack();
#endif

#ifdef _WIN32
    NovaDriverWinTimer poll_timer = {0};
    _nova_driver_win_timer_init(&poll_timer, _nova_driver_wake);
#endif
    while (!nova_abool_load(&_nova_driver.stop)) {
        /* Sleep rule В7 (see _nova_driver_inflight above): declare the
         * sleep and re-read the source in ONE critical section -- that is
         * _nova_driver_take_jobs. */
        int drained = _nova_driver_process_batch(_nova_driver_take_jobs());

        if (drained > 0) {
            /* [221.1 #2046] LOST-WAKE BELT-AND-BRACES. Live-carrier evidence
             * (conserved hub_test, 2026-11-28): an ARM_SLEEP processed by a
             * post-uv_run drain leaves a timer in the heap whose deadline the
             * NEXT uv_run's poll must honor — every static reading of the loop
             * says it does, yet the carrier sat in epoll_pwait with a timer
             * overdue by 34+ s and never fired it (the micro-window resisted
             * code-level isolation; the empirical fact stood). Cheap guarantee
             * instead of a proof: one NON-BLOCKING iteration after a batch
             * that processed anything, so the timers phase runs once more
             * with the freshly armed timer and the blocking poll below
             * recomputes its timeout with it unconditionally. It used to be a
             * self-directed async send (a kick of job_async); the same
             * iteration without a signal keeps the guarantee and leaves the
             * driver with one wake site (wait rule В7). At most one such
             * iteration per batch -- no storm: the next loop turn takes an
             * empty batch. */
            uv_run(&_nova_driver.loop, UV_RUN_NOWAIT);
            continue;   /* awake: re-read the sources, no sleep */
        }

        /* Sleep until the wake signal, a timer or any other event of the
         * loop. UV_RUN_ONCE returns when at least one event was processed.
         * A submission that found the driver declared asleep sent the
         * signal and this sleep returns for it; the job is taken at the top
         * of the loop, together with the next declaration. */
        if (nova_aint_load(&_nova_driver_door_armed)) (void)_nova_driver_sleep_door_play();
#ifdef _WIN32
        int poll_timeout = 0;
        if (poll_timer.timer) {
            uv_update_time(&_nova_driver.loop);
            poll_timeout = uv_backend_timeout(&_nova_driver.loop);
            _nova_driver_win_timer_arm(&poll_timer, poll_timeout);
        }
#endif
        uv_run(&_nova_driver.loop, UV_RUN_ONCE);
#ifdef _WIN32
        if (poll_timeout > 0) _nova_driver_win_timer_cancel(&poll_timer);
#endif
    }

#ifdef _WIN32
    _nova_driver_win_timer_close(&poll_timer);
#endif

    /* Shutdown phase: close all active handles, run loop until clean. */
    uv_close((uv_handle_t*)&_nova_driver.job_async, NULL);
    uv_close((uv_handle_t*)&_nova_driver.shutdown_async, NULL);
    /* #2049: the repeating watchdog tick must be closed too, or the loop
     * never drains. */
    uv_close((uv_handle_t*)&_nova_driver.watchdog_timer, NULL);

    /* Run loop until no active handles (drains close callbacks). */
    while (uv_loop_alive(&_nova_driver.loop)) {
        uv_run(&_nova_driver.loop, UV_RUN_NOWAIT);
    }

    uv_loop_close(&_nova_driver.loop);

#if NOVA_FIBER_ARENA_ENABLED
    nova_fiber_arena_unregister_native_stack();
#endif
#ifdef NOVA_GC_BOEHM
    /* [M-gc-thread-register-duplicate-unregister]: only if THIS thread
     * registered explicitly (GC_SUCCESS) — see alloc_boehm.c. */
    nova_gc_unregister_my_thread();
#endif
}

/* ── Async callbacks (run на driver thread inside uv_run) ────────── */

static void _nova_driver_job_async_cb(uv_async_t* h) {
    (void)h;
    (void)_nova_driver_drain_jobs();
}

static void _nova_driver_shutdown_async_cb(uv_async_t* h) {
    (void)h;
    /* No-op — flag check at loop top will exit. This handle just unblocks
     * uv_run. */
}

/* ── Job processing ──────────────────────────────────────────────── */

/* The driver's half of the sleep rule, its only site (driver thread): in
 * ONE critical section -- re-read the source (take the whole queue; inflight
 * drops by the number taken, to zero) and declare the sleep (asleep = 1).
 * A worker holding jobs.mu sees either the old declaration and a queue it
 * appends to before this read (its job is in the batch), or the new
 * declaration with inflight == 0 (the first job of the new batch owes and
 * sends the signal). */
static NovaDriverJob* _nova_driver_take_jobs(void) {
    NovaDriverJob* job;
    int32_t taken = 0;
    nova_mutex_lock(&_nova_driver.jobs.mu);
    job = _nova_driver.jobs.head;
    for (NovaDriverJob* j = job; j; j = j->next) taken++;
    _nova_driver.jobs.head = NULL;
    _nova_driver.jobs.tail = NULL;
    _nova_driver_inflight -= taken;
    if (taken > 0) _nova_driver_door_after_batch = true; /* test door only; driver thread */
    __atomic_store_n(&_nova_driver_asleep, 1, __ATOMIC_SEQ_CST);
    nova_mutex_unlock(&_nova_driver.jobs.mu);
    return job;
}

/* Process a batch taken by _nova_driver_take_jobs, outside the lock (new
   submissions go to the new queue, picked up next iteration). Returns the
   number of jobs processed. */
static int _nova_driver_process_batch(NovaDriverJob* job) {
    int n = 0;
    while (job) {
        NovaDriverJob* next = job->next;
        _nova_driver_process_job(job);
        /* Plan 83.11 Ф.2: job allocated via malloc by worker (nova_driver_submit_job
         * caller). Free after processing. Driver retains st pointers (inside job
         * union) which point to fiber-stack-allocated NovaSleepState — those live
         * separately while fiber parked. */
        free(job);
        job = next;
        n++;
    }
    return n;
}

/* The async callback of the wake signal (driver thread, inside uv_run):
   the signal means "a source changed" -- drain, nothing else. */
static int _nova_driver_drain_jobs(void) {
    return _nova_driver_process_batch(_nova_driver_take_jobs());
}

/* [221.1 #2046] Overdue-timer watchdog. The №2046 carrier sat with a sleep
 * timer overdue by 34+ s in the driver's timer heap while the driver thread
 * blocked in epoll — a lost poll-deadline/wake, invisible until someone read
 * the heap by hand. [221.1 #2049 placement fix:] the check used to run once
 * per main-loop iteration — but a driver asleep in poll runs no iterations,
 * so the very state the watch exists for was unobservable. It now runs from
 * the repeating 1 s watchdog_timer (armed in nova_driver_init), which also
 * bounds any lost poll-deadline to ~1 s by waking the loop. If the earliest
 * armed sleep is more than NOVA_DRIVER_OVERDUE_WARN_MS (5000) past due, one
 * warning line (rate-limited to one per 5 s) prints due/now/count so the
 * class is caught the moment it happens instead of at a suite timeout.
 * Diagnostic only — no state is changed. */
#define NOVA_DRIVER_OVERDUE_WARN_MS 5000ull
static void _nova_driver_overdue_timer_watch(void) {
    if (!_nova_driver_wd_head) return;
    uv_update_time(&_nova_driver.loop);
    uint64_t now = uv_now(&_nova_driver.loop);
    uint64_t min_due = 0;
    unsigned ntimers = 0;
    for (NovaSleepState* st = _nova_driver_wd_head; st; st = st->wd_next) {
        ntimers++;
        if (min_due == 0 || st->wd_due_ms < min_due) min_due = st->wd_due_ms;
    }
    if (min_due + NOVA_DRIVER_OVERDUE_WARN_MS < now) {
        static uint64_t _last_warn_ms = 0;
        if (now - _last_warn_ms >= NOVA_DRIVER_OVERDUE_WARN_MS) {
            _last_warn_ms = now;
            fprintf(stderr,
                    "nova: driver: overdue sleep timer: due=%llu ms, now=%llu ms, "
                    "overdue=%llu ms, timers=%u — a driver-loop wake was lost (#2046)\n",
                    (unsigned long long)min_due, (unsigned long long)now,
                    (unsigned long long)(now - min_due), ntimers);
        }
    }
}

/* #2049: repeating 1 s tick — the watch's only caller (see nova_driver_init). */
static void _nova_driver_watchdog_tick_cb(uv_timer_t* h) {
    (void)h;
    _nova_driver_overdue_timer_watch();
}

/* ── Plan 83.11 Ф.3: sleep state machine — driver side ──────────── */

/* Forward decls of driver-side callbacks. */
static void _nova_driver_sleep_timer_cb(uv_timer_t* h);
static void _nova_driver_sleep_close_cb(uv_handle_t* h);

/* Insert st at head of scope's armed list. Driver-thread only — no lock. */
static void _nova_driver_arm_list_insert(NovaSleepState* st) {
    NovaFiberQueue* scope = st->cancel_scope;
    if (!scope) return;
    st->next_in_scope = scope->armed_sleeps_head;
    st->pprev_in_scope = &scope->armed_sleeps_head;
    if (scope->armed_sleeps_head) {
        scope->armed_sleeps_head->pprev_in_scope = &st->next_in_scope;
    }
    scope->armed_sleeps_head = st;
}

/* O(1) unlink — driver-thread only. */
static void _nova_driver_arm_list_unlink(NovaSleepState* st) {
    /* [221.1 #2046] global watchdog list unlink — tolerant (wd_pprev is
     * NULL when the arm never reached the global insert). Every exit of an
     * armed timer funnels through this function, so the global list stays
     * exact. */
    if (st->wd_pprev) {
        *(st->wd_pprev) = st->wd_next;
        if (st->wd_next) st->wd_next->wd_pprev = st->wd_pprev;
        st->wd_pprev = NULL;
        st->wd_next = NULL;
    }
    if (!st->pprev_in_scope) return;  /* already unlinked or never inserted */
    *(st->pprev_in_scope) = st->next_in_scope;
    if (st->next_in_scope) {
        st->next_in_scope->pprev_in_scope = st->pprev_in_scope;
    }
    st->pprev_in_scope = NULL;
    st->next_in_scope = NULL;
}

/* ARM_SLEEP job handler — driver thread. */
static void _nova_driver_handle_arm_sleep(NovaSleepState* st, uint64_t ms) {
    if (!st) return;

    /* Init timer on driver's loop. */
    int rc = uv_timer_init(&_nova_driver.loop, &st->timer);
    if (rc != 0) {
        fprintf(stderr, "nova: driver uv_timer_init failed: %s\n", uv_strerror(rc));
        /* Move to CLOSED so worker fiber unparks (with error semantics — TBD). */
        /* By pointer: the sleeper published itself (st->expected_co, set by
         * _nova_sleep_via_driver before the ARM_SLEEP submission) and does
         * not leave the sleep before CLOSED -- published by the wake. */
        nova_goready_publish_to(st->owner, st->expected_co, _nova_sleep_publish_closed, st);
        return;
    }
    st->timer.data = st;

    /* Insert into scope's armed list BEFORE starting timer — если timer
     * fires immediately (ms=0), timer_cb might run synchronously? Actually
     * uv_timer_start with 0 fires on next loop iteration, not immediately.
     * But safe to insert first regardless. */
    _nova_driver_arm_list_insert(st);

    /* Transition NEW → ARMED. Single-mutator: no CAS needed for this transition.
     * RELEASE-store so worker's ACQUIRE-load sees it. */
    nova_aint_store(&st->stage, NOVA_SLEEP_DRV_ARMED);

    /* Start timer — может fire prior to return if ms is very small + something
     * weird, но libuv guarantees timer_cb runs only inside uv_run. We're called
     * from uv_run already (job_async_cb path). Timer registered to fire next
     * iteration. */
    st->start_ns = uv_hrtime();
    st->duration_ms = ms;
    rc = nova_timer_start_rel(&st->timer, _nova_driver_sleep_timer_cb, ms);
    if (rc != 0) {
        fprintf(stderr, "nova: driver uv_timer_start failed: %s\n", uv_strerror(rc));
        /* #2521: the timer lives on the sleep frame. Claim close before
         * a queued cancel can claim it, then publish CLOSED from close_cb. */
        nova_aint_store(&st->stage, NOVA_SLEEP_DRV_FIRING);
        uv_close((uv_handle_t*)&st->timer, _nova_driver_sleep_close_cb);
        return;
    }

    /* [221.1 #2046] global watchdog list: record the due time (uv_now was
     * just refreshed by nova_timer_start_rel) and link globally. Tolerant
     * unlink lives in _nova_driver_arm_list_unlink — every exit of an armed
     * timer funnels through it (close_cb on fire/cancel, the failure path
     * above), so the global list mirrors the per-scope one exactly. */
    st->wd_due_ms = uv_now(&_nova_driver.loop) + ms;
    st->wd_pprev = &_nova_driver_wd_head;
    st->wd_next = _nova_driver_wd_head;
    if (_nova_driver_wd_head) _nova_driver_wd_head->wd_pprev = &st->wd_next;
    _nova_driver_wd_head = st;
}

/* Timer fired naturally (sleep duration elapsed). Driver thread. */
static void _nova_driver_sleep_timer_cb(uv_timer_t* h) {
    NovaSleepState* st = (NovaSleepState*)h->data;
    if (!st || nova_aint_load(&st->stage) != NOVA_SLEEP_DRV_ARMED) return;
    uint64_t left = _nova_sleep_rearm_early(st, _nova_driver_sleep_timer_cb);
    if (left) {
        st->wd_due_ms = uv_now(h->loop) + left;
        return;
    }

    /* CAS ARMED → FIRING. Loser = cancel-job won race; cancel path will
     * uv_close. We just exit. */
    int32_t expected = NOVA_SLEEP_DRV_ARMED;
    if (!nova_aint_cas(&st->stage, &expected, NOVA_SLEEP_DRV_FIRING)) {
        return;
    }

    /* Won — initiate close. close_cb will wake worker fiber. */
    uv_close((uv_handle_t*)&st->timer, _nova_driver_sleep_close_cb);
}

/* Serialize the zero transition with registration of the sole consumer.
 * Main's acquire poll can retire the scope as soon as zero is published,
 * so snapshot both destinations before the decrement. */
static uv_once_t driver_ack_once = UV_ONCE_INIT;
static uv_mutex_t driver_ack_mu;

static void driver_ack_init(void) {
    if (uv_mutex_init(&driver_ack_mu)) abort();
}

static void driver_ack_lock(void) {
    uv_once(&driver_ack_once, driver_ack_init);
    uv_mutex_lock(&driver_ack_mu);
}

static void driver_ack_unlock(void) {
    uv_mutex_unlock(&driver_ack_mu);
}

typedef struct NovaDriverAckWait {
    mco_coro* co;
    NovaSpawnCtxBase* base;
    NovaOwnerTicket ticket;
} NovaDriverAckWait;

static void driver_ack_complete(NovaFiberQueue* scope, bool rollback) {
    driver_ack_lock();
    NovaDriverAckWait wait = {0};
    if (scope->driver_ack_wait) wait = *scope->driver_ack_wait;
    int owner = scope->driver_ack_owner;
    int32_t previous = rollback
        ? __atomic_fetch_sub(&scope->pending_driver_jobs, 1, __ATOMIC_ACQ_REL)
        : __atomic_fetch_sub(&scope->pending_driver_jobs, 1, __ATOMIC_RELEASE);
    /* Leave a token even if another wake already made the waiter runnable.
     * Its next park commit must see the zero published above. */
    bool dispatch = previous == 1 && wait.base && !wait.ticket.generation
                    && nova_published_elect(wait.co, wait.base);
    driver_ack_unlock();
    if (previous != 1) return;
    if (dispatch) _nova_goready_dispatch(wait.co, wait.base);
    /* A local or pinned fiber can be driven by its owner. Validate its
     * ticket before touching the park word, even if it has already run. */
    if (wait.ticket.generation)
        nova_owner_wake_published(wait.ticket, wait.co, wait.base);
    if (owner) nova_owner_ready(owner, NULL);
}

void nova_driver_rollback_ack(NovaFiberQueue* scope) {
    driver_ack_complete(scope, true);
}

static nova_bool driver_ack_done(void* ctx) {
    NovaFiberQueue* scope = ctx;
    if (nova_aint_load(&scope->pending_driver_jobs) == 0) return true;
    /* A pre-existing wake token may carry no ordering from completion.
     * Serialize a nonzero read with the publisher before committing to park. */
    driver_ack_lock();
    bool done = nova_aint_load(&scope->pending_driver_jobs) == 0;
    driver_ack_unlock();
    return done;
}

void nova_driver_await_ack(NovaFiberQueue* scope) {
    if (!nova_aint_load(&scope->pending_driver_jobs)) return;
    mco_coro* co = mco_running();
    NovaSpawnCtxBase* base = mco_get_user_data(co);
    NovaDriverAckWait wait = {co, base, nova_owner_arm(nova_owner_generation(base))};

    driver_ack_lock();
    scope->driver_ack_wait = &wait;
    driver_ack_unlock();

    /* Completion either sees the registered waiter or has already published
     * zero. The park commit rechecks zero before yielding, and a concurrent
     * wake leaves a token or dispatches the fiber. Cancellation may wake us
     * early, but the driver still needs the scope until it acknowledges. */
    nova_sched_park_until(_nova_active_scope, _nova_active_slot,
                          driver_ack_done, scope);

    /* Pair with completion's snapshot and dispatch election before this
     * stack record can go away, even if the predicate saw zero inline. */
    driver_ack_lock();
    scope->driver_ack_wait = NULL;
    driver_ack_unlock();
    nova_owner_disarm(wait.ticket);
}

bool nova_driver_ack_or_notify(NovaFiberQueue* scope, int owner) {
    if (!nova_aint_load(&scope->pending_driver_jobs)) return true;
    driver_ack_lock();
    bool done = nova_aint_load(&scope->pending_driver_jobs) == 0;
    if (!done) scope->driver_ack_owner = owner;
    driver_ack_unlock();
    return done;
}

/* CANCEL_SCOPE job handler — driver thread. */
static void _nova_driver_handle_cancel_scope(NovaFiberQueue* scope) {
    if (!scope) return;

    /* Walk armed list. Single-mutator (driver) — no race на list itself.
     * BUT: list modifications (insert/unlink) might happen while we iterate?
     * NO — both insert (ARM_SLEEP) и unlink (close_cb) run on driver thread.
     * We're on driver thread now. No concurrent modification possible.
     *
     * BUT: uv_close inside the loop schedules close_cb to run later. close_cb
     * will unlink st. So we must save next pointer BEFORE calling uv_close. */
    NovaSleepState* st = scope->armed_sleeps_head;
    while (st) {
        NovaSleepState* next = st->next_in_scope;

        /* CAS ARMED → CANCEL_REQ. Loser = timer_cb won (will close itself). */
        int32_t expected = NOVA_SLEEP_DRV_ARMED;
        if (nova_aint_cas(&st->stage, &expected, NOVA_SLEEP_DRV_CANCEL_REQ)) {
            uv_close((uv_handle_t*)&st->timer, _nova_driver_sleep_close_cb);
        }
        /* CAS loser: timer_cb already won, will close. Skip. */

        st = next;
    }

    driver_ack_complete(scope, false);
}

/* №2335: the spawn parent indexes CANCEL_SCOPE, but a nested body's
 * owner is identified by its parking queue and queue-local slot. The
 * driver already links every armed timer globally, including timers whose
 * cancel_scope differs from their parking queue. Recheck the wait's latch
 * and deadline mark so a delayed job cannot cut short a subsequent sleep. */
static void _nova_driver_handle_cancel_slot(NovaFiberQueue* scope, int slot) {
    if (!scope || slot < 0) return;

    for (NovaSleepState* st = _nova_driver_wd_head; st; st = st->wd_next) {
        if (st->scope == scope && st->slot == slot &&
            nova_sched_wait_interrupted(scope, slot, st->wait_mark)) {
            int32_t expected = NOVA_SLEEP_DRV_ARMED;
            if (nova_aint_cas(&st->stage, &expected, NOVA_SLEEP_DRV_CANCEL_REQ)) {
                uv_close((uv_handle_t*)&st->timer, _nova_driver_sleep_close_cb);
            }
        }
    }

    /* Same lifetime contract as _handle_cancel_scope (§12.31): decrement
     * AFTER we're done dereferencing `scope`'s fields, so the submitter's
     * fence (nova_supervised_run_impl's pending_driver_jobs wait,
     * which every `supervised{}` frame — incl. the owner — runs before
     * returning) keeps the stack frame alive until here. */
    driver_ack_complete(scope, false);
}

/* CANCEL_TIMER job handler — driver thread. Single-timer cancel (для
 * cleanup callbacks of linked tokens etc). */
static void _nova_driver_handle_cancel_timer(NovaSleepState* st,
                                            NovaFiberQueue* scope,
                                            NovaDriverJob* job) {
    if (!st) return;
    /* Resolve the node BEFORE touching it (Vela В2: a wake addresses its
     * addressee through a record that is alive). `st` points into the
     * stack frame of the sleep that queued this job, and that fiber is
     * free to leave -- and its frame to be reused by the next fiber's
     * sleep -- as soon as another path closed the timer: the scope's
     * CANCEL_SCOPE job, or the timer's own expiry. A CANCEL_TIMER
     * processed after that used to CAS a stage on a frame that was gone
     * (registry 221.1, the detector on cancel_after_walk_interrupts_waits).
     * The armed list is the driver's own registry: one entry per live
     * armed sleep, unlinked by this same thread before CLOSED is
     * published, so an entry cannot name a sleep whose fiber has left.
     * Identity is the pointer AND the job: the same stack address can
     * already carry a later sleep, and that one has its own cancel job
     * or none. */
    int live = 0;
    for (NovaSleepState* e = scope ? scope->armed_sleeps_head : NULL; e;
         e = e->next_in_scope) {
        if (e == st && e->cancel_job == (void*)job) {
            live = 1;
            break;
        }
    }
    /* The scope's frame is not dereferenced after this point. */
    if (scope) {
        driver_ack_complete(scope, false);
    }
    if (!live) return;
    int32_t expected = NOVA_SLEEP_DRV_ARMED;
    if (nova_aint_cas(&st->stage, &expected, NOVA_SLEEP_DRV_CANCEL_REQ)) {
        uv_close((uv_handle_t*)&st->timer, _nova_driver_sleep_close_cb);
    }
}

/* close_cb — final stage. Driver thread. Wakes the sleeping fiber BY
 * POINTER (wait rule В2, mn-coding-conventions.md §16; rework 2026-12-08).
 *
 * The driver holds the sleeper's coroutine: st->expected_co, written by the
 * sleeper itself (_nova_sleep_via_driver) BEFORE it submitted ARM_SLEEP. That
 * is the wait node of a driver sleep. Its lifetime is exact: the fiber does
 * not leave the sleep before the stage is CLOSED, and this callback is the
 * only writer of CLOSED for an armed timer -- so at the moment of the wake
 * the coroutine is alive: not yet parked (nova_goready latches READY on it
 * and the predicate path returns it at once), or parked in nova_gopark
 * (nova_goready's single-winner election, WAIT -> DISPATCHED).
 *
 * What was wrong before. The wake went two ways, neither by the pointer the
 * driver already held:
 *   - "normal path" was already nova_goready(expected_co) (№656);
 *   - the mismatch sub-case B read parked_co[slot] back and compared it with
 *     expected_co (nova_sched_wake_expected): the identity of the addressee
 *     was derived from the SLOT, and the wake hung on a Dekker dance between
 *     the CLOSED store and the sleeper's slot mark. The pointer needs no
 *     dance: the ready-before-park latch (nova_goready R3 / nova_gopark G3)
 *     covers "wake before park" by construction, with no slot resolve --
 *     the same argument the normal path already carried (№656).
 * The sub-case A/B split is kept for what it really decides -- whether the
 * slot record of the sleeper must be invalidated (A) -- not for how to wake.
 *
 * The owner ticket is copied while the sleeper still owns its frame.
 * Only the winning dispatch rings the local pump. A late ring must match
 * both the owner and its outstanding sleep. */
static void _nova_driver_sleep_close_cb(uv_handle_t* h) {
    NovaSleepState* st = (NovaSleepState*)h->data;
    if (!st) return;
    /* Snapshot before CLOSED permits the sleeping fiber to unwind. */
    const NovaOwnerTicket ticket = st->owner;
    mco_coro* const expected_co = st->expected_co;
    NovaFiberQueue* const sleep_scope = st->scope;
    const int slot = st->slot;

    /* Unlink from armed list (driver-only). */
    _nova_driver_arm_list_unlink(st);

    /* [M-mn-spawnctx-corruption-cancel-wake] fix (Plan 211 family): ACQUIRE-load
     * `count` BEFORE indexing `fibers[]`. This driver-thread read raced against
     * the WORKER thread's nova_scope_grow (fibers.h) — an unsynchronized
     * realloc-style swap of the `fibers`/`fiber_ctx`/... array pointers, run
     * under the worker's `slot_lock`, which is invisible to THIS unlocked
     * cross-thread reader. Under a shower of concurrent spawns (e.g. 2000
     * fibers all racing array growth while a 30ms sleep's close_cb already
     * fires on the driver thread), a plain (non-atomic) read of `sc->count`
     * has no happens-before edge with the grow's plain store of `sc->fibers`
     * — this thread could observe a FRESH (post-grow) `count` alongside a
     * STALE (pre-grow, since-abandoned, smaller) `fibers` array pointer,
     * indexing `sl` past that old buffer's bounds into adjacent heap memory
     * (gdb: `_nova_fiber_scope`/free-list garbage matches exactly this OOB
     * read). Mirrors the ALREADY-CORRECT pattern used by
     * nova_runtime_worker_pump_scope's cancel-delivery path (runtime.c):
     * "ACQUIRE-load on count pairs with the RELEASE-store in
     * nova_scope_alloc_slot, ensuring we see fibers[slot]=co when we observe
     * count=slot+1" — that site had it right; this one didn't. The RELEASE
     * store on `scope->count` (nova_scope_alloc_slot, fibers.h) happens
     * program-order-after nova_scope_grow's array-pointer writes on the
     * worker thread, so an ACQUIRE-load here that observes `sl < sc_count`
     * is guaranteed to also observe the fully-grown, correctly-sized
     * `fibers` array — no OOB read possible. */
    int sc_count = sleep_scope ? __atomic_load_n(&sleep_scope->count, __ATOMIC_ACQUIRE) : 0;
    mco_coro* actual_co = (sleep_scope && slot >= 0 && slot < sc_count) ? sleep_scope->fibers[slot] : NULL;

    if (actual_co != expected_co && expected_co &&
        mco_status(expected_co) == MCO_SUSPENDED) {
        /* Sub-case A (WRONG-FIBER, the sleeper is alive): scope->fibers[slot]
         * is not expected_co -- fibers[slot] became NULL while expected_co was
         * parked (STALE race: alloc_slot saw NULL+parked=true and skipped the
         * slot). Invalidate expected_co's slot record so its epilogue does NOT
         * call nova_scope_free_slot (the slot is unowned now -- no new fiber
         * took it thanks to Fix A in alloc_slot). Use -2 sentinel (< 0, not -1). */
        NovaSpawnCtxBase* displaced_ctx = (NovaSpawnCtxBase*)mco_get_user_data(expected_co);
        if (displaced_ctx) {
            displaced_ctx->_nova_worker_slot = -2;  /* DISPLACED: epilogue skips free_slot */
        }
    }
    /* (Sub-case B -- the slot names another fiber and expected_co is not
     * suspended -- changes nothing for the wake: the addressee is the
     * pointer, and a coroutine that is not parked takes the latch as a
     * no-op or a spurious READY at worst. For a driver sleep it is
     * unreachable: the sleeper leaves only after this CLOSED store.) */

    /* Publish CLOSED -- AFTER the wake, not before it (Vela В2, see
     * nova_goready_publish). Until CLOSED the sleeper cannot leave the
     * sleep, so the pointer above is alive for the whole wake; published
     * first, it let the fiber return, die and have its memory taken by
     * the next spawn while this thread was still in nova_goready. */
    nova_goready_publish_to(ticket, expected_co, _nova_sleep_publish_closed, st);

    /* One wake, by pointer, both sub-cases. By-co wake: goready wins
     * WAIT->DISPATCHED, transitions fiber_state PARKED->IDLE, clears
     * parked[slot]/parked_co[slot], and dispatches expected_co to its home
     * worker. №656: strictly BY-CO, never a slot resolve. The old slot wake
     * and its comment ("the latch closes the wake-before-park race") were
     * true only with an ALREADY published parked_co[slot] -- not for the
     * FIRST park of a fresh slot. Window: the fiber passed the predicate
     * fast-path and walks from submit to mark_slot; close_cb reads
     * parked_co==NULL and the slot wake silently drops the wakeup. After
     * uv_close nobody is left to wake the fiber: the bare-park channel is
     * off in driver mode (runtime.c), the token is idempotent -- WAIT
     * forever. For an ordinary sleep the window is unreachable (close_cb
     * comes after ms, the fiber parked long ago); only a mass cancel that
     * queues CANCEL_SCOPE right behind ARM_SLEEP opens it, and preemption
     * on few CPUs stretches it to milliseconds. These are exactly the
     * 62-second hangs of presume_446_stress (registry №656): Linux/2 CPU
     * ~1/10. The ready-before-park latch (R3/G3, nova_sched.h) covers
     * "wake before park" BY CONSTRUCTION, with no slot resolve. */
    /* The wake itself is the nova_goready_publish call above: the election
     * and (for a suspended fiber) the dispatch, both with the fiber alive. */
}

/* ── Plan 83.11 Ф.4: blocking offload via driver UV loop ──────────
 *
 * ARM_BLOCKING job handler — driver thread.
 *
 * Worker submits this job instead of calling uv_queue_work(nova_current_loop())
 * directly. Driver calls uv_queue_work on its own loop so the threadpool
 * work_cb / after_cb are anchored to the single driver UV loop.
 *
 * after_work_cb (_nova_blocking_after_cb in fibers.h) runs on driver thread:
 *   done = true (RELEASE), then the wake of the parked fiber
 *
 * Wake-before-park race: if after_work_cb fires before worker reaches
 * nova_sched_park_until, the park_until fast-path predicate check
 * (_nova_blocking_is_done) returns true immediately → no yield needed.
 * For the case when nova_sched_find_state returns NULL (state not yet
 * created by nova_sched_register_pending): the RELEASE store to st->done
 * is still visible to the worker's ACQUIRE load in the park_until fast-path,
 * so the predicate returns true and the fiber skips parking entirely. */
static void _nova_driver_handle_arm_blocking(NovaBlockingState* st) {
    if (!st) return;
    int rc = uv_queue_work(&_nova_driver.loop, &st->work,
                           _nova_blocking_work_cb, _nova_blocking_after_cb);
    if (rc != 0) {
        fprintf(stderr, "nova: driver uv_queue_work(ARM_BLOCKING) failed: %s\n",
                uv_strerror(rc));
        /* uv_queue_work has no failure to report on libuv >= 1.x (it
         * returns 0 and queues the item even when the pool cannot grow),
         * so this branch is unreachable. Had it failed, no work would be
         * queued and no after_work_cb would come: the waiter would park
         * for ever. Hand it what the after callback would -- done, then
         * one wake by the waiter's own pointer, the same proof of identity
         * as _nova_blocking_after_cb (NovaBlockingState.waiter, wait rule
         * В2) -- instead of a fatal under a parked fiber. The leaf stays
         * unrun; the fiber goes on and its caller sees that. */
        nova_abool_store(&st->done, true);
        nova_sched_wake_expected(st->scope, st->slot, st->waiter);
    }
}

/* ── Job dispatch ────────────────────────────────────────────────── */

static void _nova_driver_process_job(NovaDriverJob* job) {
    switch (job->kind) {
    case NOVA_DRV_JOB_ARM_SLEEP:
        _nova_driver_handle_arm_sleep(job->u.arm_sleep.st, job->u.arm_sleep.ms);
        break;
    case NOVA_DRV_JOB_CANCEL_SCOPE:
        _nova_driver_handle_cancel_scope(job->u.cancel_scope.scope);
        break;
    case NOVA_DRV_JOB_CANCEL_TIMER:
        _nova_driver_handle_cancel_timer(job->u.cancel_timer.st,
                                         job->u.cancel_timer.scope, job);
        break;
    case NOVA_DRV_JOB_ARM_BLOCKING:
        _nova_driver_handle_arm_blocking(job->u.arm_blocking.st);
        break;
    case NOVA_DRV_JOB_CANCEL_SLOT:  /* №398 */
        _nova_driver_handle_cancel_slot(job->u.cancel_slot.scope, job->u.cancel_slot.slot);
        break;
    default:
        fprintf(stderr, "nova: driver unknown job kind %d\n", (int)job->kind);
        break;
    }
}


