/* Plan 22 Ф.2: глобальный uv_loop_t lifecycle.
 *
 * Vela — M:N-движок конкурентности Nova; этот файл — событийный цикл (uv_loop).
 * Бренд-имя рантайма — docs/dev/naming-conventions.md §1.2, план 224
 * (идентификаторы/ABI не переименованы).
 *
 * Простая реализация:
 *   - один static uv_loop_t* (использует uv_default_loop())
 *   - флаг initialized: bool
 *   - init и close — идемпотентные
 *
 * Close-логика: при uv_loop_close возможен UV_EBUSY если есть active
 * handles (forgot to close timer / socket / fs req etc.). В таком случае
 * walk-and-close с retry-loop, max 100 iterations против infinite hang.
 *
 * Под bootstrap (single-thread) — без локов. Под M:N (Plan 23) loop
 * станет per-worker, эта реализация сменится.
 */

/* Plan 22 F2: NOVA_USE_LIBUV mandatory — `#error` если не defined. */
#ifndef NOVA_USE_LIBUV
#  error "Plan 22 F2: NOVA_USE_LIBUV is mandatory."
#endif

#include "env_read.h"
#include "eventloop.h"
#include <stdio.h>
#include <stdlib.h>

#if defined(__linux__) && (defined(NOVA_MANAGED_SHUTDOWN) || defined(NOVA_GC_BOEHM))
#define NOVA_SIGNAL_BACKEND 1
#include <stdatomic.h>
#ifndef NOVA_MANAGED_SHUTDOWN
#define NOVA_LAZY 1
static uv_async_t lazy_wake;
static int lazy_prepared;
static void lazy_restore(void);
#endif
#include <signal.h>
static struct sigaction saved_int, saved_term;
static atomic_int shutdown_installed;
#ifdef NOVA_GC_BOEHM
static void shutdown_forget_tokens(void);
#endif
#endif
static uv_mutex_t shutdown_lock;
static uv_loop_t* _evloop = NULL;
static int        _evloop_state = 0;  /* 0 = uninit, 1 = active, 2 = closed */

/* Plan 44.6 Layer 3: TLS storage. Initialised lazily — main thread в
 * nova_evloop_init(), worker thread в _worker_main (runtime.c).
 * Fallback path в nova_current_loop() — если NULL, set к global default. */
#ifdef _MSC_VER
__declspec(thread) uv_loop_t* _nova_current_loop = NULL;
#else
__thread uv_loop_t* _nova_current_loop = NULL;
#endif

/* Plan 83.3 Ф.1: blocking-offload threadpool sizing.
 *
 * libuv's default threadpool is 4 threads — мало для blocking-FFI
 * offload (Plan 83.3: blocking { } уводит работу в этот пул). Читаем
 * NOVA_BLOCKING_THREADS и пробрасываем в UV_THREADPOOL_SIZE — libuv
 * читает его лениво при первом uv_queue_work через uv_once. Поэтому
 * выставлять обязательно ДО первого blocking-offload'а; nova_evloop_init
 * вызывается из main-prelude задолго до user-кода.
 *
 * Уважаем уже выставленный пользователем UV_THREADPOOL_SIZE. Default —
 * 64 (паритет с spec D50 §4). Невалидный NOVA_BLOCKING_THREADS →
 * warning + default. libuv сам клампит к [1, 1024]. */
static void _nova_init_blocking_threadpool(void) {
    char probe[16];
    size_t probelen = sizeof(probe);
    if (uv_os_getenv("UV_THREADPOOL_SIZE", probe, &probelen) != UV_ENOENT) {
        return;  /* пользователь уже задал — не перетираем */
    }
    const char* size = "64";
    char nbuf[16];
    const char* n = nova_env_read("NOVA_BLOCKING_THREADS");
    if (n && *n) {
        char* end = NULL;
        long v = strtol(n, &end, 10);
        if (end && *end == '\0' && v >= 1 && v <= 1024) {
            snprintf(nbuf, sizeof(nbuf), "%ld", v);
            size = nbuf;
        } else {
            fprintf(stderr,
                "nova: warning: invalid NOVA_BLOCKING_THREADS='%s' "
                "(expected integer 1..1024), using default 64\n", n);
        }
    }
    nova_env_release(n);
    uv_os_setenv("UV_THREADPOOL_SIZE", size);
}

void nova_evloop_init(void) {
    if (_evloop_state != 0) return;  /* idempotent */
    /* Plan 83.3 Ф.1: до создания loop'а и первого uv_queue_work. */
    _nova_init_blocking_threadpool();
    _evloop = uv_default_loop();
    if (!_evloop) {
        fprintf(stderr, "nova: uv_default_loop() returned NULL\n");
        abort();
    }
    _evloop_state = 1;
    /* Plan 44.6 Layer 3: main thread current loop = global default.
     * Worker threads set'ят own loop в _worker_main. */
    _nova_current_loop = _evloop;
}

uv_loop_t* nova_evloop(void) {
    if (_evloop_state == 0) {
        /* Lazy auto-init — обычно main-prelude вызывает init явно,
         * но защита на случай если что-то лезет в evloop раньше. */
        nova_evloop_init();
    }
    if (_evloop_state == 2) {
        fprintf(stderr,
            "nova: nova_evloop() called after close — use-after-close bug\n");
        return NULL;
    }
    return _evloop;
}

uv_loop_t* nova_current_loop(void) {
    if (_nova_current_loop) return _nova_current_loop;
    /* Fallback: TLS не set'нут (main thread где evloop_init ещё не
     * fired либо thread без runtime.init). Lazily берём global default. */
    _nova_current_loop = nova_evloop();
    return _nova_current_loop;
}

bool nova_evloop_is_initialized(void) {
    return _evloop_state == 1;
}

/* Walk callback: close any handle that's not already closing. */
static void _evloop_close_walk_cb(uv_handle_t* handle, void* arg) {
    (void)arg;
    if (!uv_is_closing(handle)) {
        uv_close(handle, NULL);
    }
}

void nova_evloop_close(void) {
    if (_evloop_state != 1) return;  /* not active, no-op */

#ifdef NOVA_LAZY
    if (lazy_prepared) lazy_restore();
#endif
    /* Попытка close — если active handles остались, walk-and-close,
     * затем drain pending callbacks через uv_run, повторить. Max 100
     * iterations против infinite loop. */
    int attempts = 0;
    while (attempts < 100) {
        int rc = uv_loop_close(_evloop);
        if (rc == 0) {
            /* Чистый close. */
            _evloop_state = 2;
            _evloop = NULL;
#if defined(NOVA_SIGNAL_BACKEND)
#ifdef NOVA_LAZY
            if (lazy_prepared) {
                lazy_prepared = 0;
#else
            if (shutdown_installed) {
                sigaction(SIGINT, &saved_int, NULL);
                sigaction(SIGTERM, &saved_term, NULL);
#endif
#ifdef NOVA_GC_BOEHM
                shutdown_forget_tokens();
#endif
                uv_mutex_destroy(&shutdown_lock);
                shutdown_installed = 0;
            }
#endif
            return;
        }
        if (rc != UV_EBUSY) {
            fprintf(stderr,
                "nova: uv_loop_close returned %d (%s), giving up\n",
                rc, uv_strerror(rc));
            _evloop_state = 2;
            _evloop = NULL;
            return;
        }
        /* UV_EBUSY — есть active handles. Закрыть все, drain. */
        uv_walk(_evloop, _evloop_close_walk_cb, NULL);
        uv_run(_evloop, UV_RUN_DEFAULT);
        attempts++;
    }

    fprintf(stderr,
        "nova: nova_evloop_close: failed to close loop after 100 attempts "
        "(handles stuck?). Forcing exit.\n");
    _evloop_state = 2;
    _evloop = NULL;
}

static void _evloop_count_walk_cb(uv_handle_t* handle, void* arg) {
    int* counter = (int*)arg;
    if (!uv_is_closing(handle)) {
        (*counter)++;
    }
}

int nova_evloop_active_handles(void) {
    if (_evloop_state != 1 || !_evloop) return 0;
    int count = 0;
    uv_walk(_evloop, _evloop_count_walk_cb, &count);
    return count;
}

/* Process shutdown delivery. */
#include "nova_rt.h"  /* для NovaFiberQueue (тут нужен complete type) */

#include "io_wait.h"
#include <signal.h>
#ifdef NOVA_INVALID_SHUTDOWN
#error "invalid [runtime] shutdown: expected default or managed"
#endif

/* D92. The reason is process-lifetime state. A wait only owns a
 * registration, never the signal handlers. No callback touches Nova code
 * in asynchronous signal context: libuv dispatches on the main loop. */
static nova_atomic_int shutdown_reason;
/* Stack-owned through unregister + unlink. All links are protected
 * by shutdown_lock. Only the main loop thread changes the uv reference. */
typedef struct ShutdownWait {
    NovaIoWaitNode node;
    NovaIoOutcome outcome;
    struct ShutdownWait *next, **link;
} ShutdownWait;
static ShutdownWait* shutdown_waiters;
static unsigned shutdown_main_refs;
#ifdef NOVA_LAZY
#define _sigint_handle lazy_wake
#else
static uv_signal_t _sigint_handle;
#endif
#if defined(NOVA_SIGNAL_BACKEND)
#ifdef NOVA_MANAGED_SHUTDOWN
static uv_signal_t shutdown_term;
#endif
#ifdef NOVA_GC_BOEHM
#include <gc.h>
/* Atomic (unscanned) slots hold disappearing links, never GC roots.
 * Sweep cleared slots at registration and drain on first delivery/exit. */
typedef struct Subscription {
    void* weak;
    struct Subscription* next;
} Subscription;
static Subscription* subscriptions;

static void* promote_token(void* slot) {
    return ((Subscription*)slot)->weak;
}

static void deliver_token(NovaCancelToken* t, int sig) {
    nova_cancel_token_cancel_reason(t,
        nova_cancel_box_str(nova_str_from_cstr(sig == SIGINT ? "SIGINT" : "SIGTERM")));
}

static void drain_subscriptions(Subscription* list, int sig) {
    while (list) {
        Subscription* next = list->next;
        NovaCancelToken* t = GC_call_with_alloc_lock(promote_token, list);
        GC_unregister_disappearing_link(&list->weak);
        if (sig && t) deliver_token(t, sig);
        GC_free(list);
        list = next;
    }
}
static void shutdown_forget_tokens(void) {
    drain_subscriptions(subscriptions, 0);
    subscriptions = NULL;
}
#endif

static void shutdown_signal(uv_signal_t* handle, int sig) {
    (void)handle;
    uv_mutex_lock(&shutdown_lock);
#ifdef NOVA_GC_BOEHM
    Subscription* pending = NULL;
#endif
    int32_t empty = 0;
    if (nova_aint_cas(&shutdown_reason, &empty, sig)) {
#ifdef NOVA_GC_BOEHM
        pending = subscriptions;
        subscriptions = NULL;
#endif
        for (ShutdownWait* w = shutdown_waiters; w; w = w->next) {
            if (nova_io_publish_ready(&w->outcome)) nova_wait_wake(&w->node);
        }
    }
    uv_mutex_unlock(&shutdown_lock);
#ifdef NOVA_GC_BOEHM
    drain_subscriptions(pending, sig);
#endif
}
#endif

#ifdef NOVA_LAZY
#include <errno.h>
_Static_assert(ATOMIC_INT_LOCK_FREE == 2, "signal handler requires lock-free int");
static atomic_int captured, accepting, handlers;

/* The signal context touches only lock-free scalars and nova_wake_signal.
 * Reserve the first signal before coalescing notifications. */
static void lazy_capture(int sig) {
    int saved = errno;
    atomic_fetch_add(&handlers, 1);
    if (atomic_load(&accepting)) {
        int none = 0;
        if (atomic_compare_exchange_strong(&captured, &none, sig))
            nova_wake_signal(&lazy_wake);
    } else {
        /* A handler selected just before restoration may run afterwards. */
        raise(sig);
    }
    atomic_fetch_sub(&handlers, 1);
    errno = saved;
}

static void lazy_dispatch(uv_async_t* handle) {
    (void)handle;
    uv_mutex_lock(&shutdown_lock);
    int sig = shutdown_installed ? atomic_load(&captured) : 0;
    uv_mutex_unlock(&shutdown_lock);
    if (sig) shutdown_signal(NULL, sig);
}

#define NOVA_LAZY_QUIESCE_TICK_NS 50000LL  /* 50 us: the tick of the test doors (sync.h) */

/* Rule V4 (docs/dev/mn-coding-conventions.md, section 16): no spin. The
 * thread sleeps between reads; it yields the CPU instead of turning.
 * A handler that incremented `handlers` before the read below finishes its
 * few lock-free steps. One that increments after it has read `accepting`
 * AFTER the store above (seq_cst: its read follows its increment, the
 * increment follows the read of `handlers`) and takes the raise branch.
 * So `handlers == 0` on return is not a claim that no late entry exists:
 * the flag does that work, the wait only covers the entries already in
 * flight. A sleep that returns early (EINTR) is harmless: the word is read
 * again. No bound on purpose: nothing safe is left to do while a handler
 * is in flight. */
static void lazy_quiesce(void) {
    atomic_store(&accepting, 0);
    while (atomic_load(&handlers)) _nova_os_thread_sleep_ns(NOVA_LAZY_QUIESCE_TICK_NS);
}

static void lazy_restore(void) {
    if (!shutdown_installed) return;
    if (sigaction(SIGTERM, &saved_term, NULL) || sigaction(SIGINT, &saved_int, NULL))
        abort();
    lazy_quiesce();
    shutdown_installed = 0;
}

/* Called under shutdown_lock after reserving the subscription. Only the
 * main loop owns the async handle, including when a worker activates. */
static int lazy_activate(int* replay) {
    struct sigaction sa = {0};
    sa.sa_handler = lazy_capture;
    sigemptyset(&sa.sa_mask);
    sa.sa_flags = SA_RESTART;
    atomic_store(&accepting, 1);
    if (sigaction(SIGINT, &sa, &saved_int)) {
        lazy_quiesce();
        return 0;
    }
    if (sigaction(SIGTERM, &sa, &saved_term)) {
        if (sigaction(SIGINT, &saved_int, NULL)) abort();
        lazy_quiesce();
        *replay = atomic_exchange(&captured, 0);
        return 0;
    }
    shutdown_installed = 1;
    return 1;
}
#endif

nova_bool app_shutdown_subscribe(NovaCancelToken* token) {
#if defined(NOVA_SIGNAL_BACKEND) && defined(NOVA_GC_BOEHM)
#ifdef NOVA_LAZY
    if (!lazy_prepared) return false;
#else
    if (!shutdown_installed) return false;
#endif
    uv_mutex_lock(&shutdown_lock);
    int sig = nova_aint_load(&shutdown_reason);
    if (!sig) {
        Subscription** at = &subscriptions;
        while (*at) {
            Subscription* slot = *at;
            NovaCancelToken* live = GC_call_with_alloc_lock(promote_token, slot);
            if (live && !nova_cancel_token_is_cancelled(live)) {
                at = &slot->next;
                continue;
            }
            *at = slot->next;
            GC_unregister_disappearing_link(&slot->weak);
            GC_free(slot);
        }
        Subscription* s = GC_malloc_atomic_uncollectable(sizeof(*s));
        if (!s) abort();
        s->weak = token;
        if (GC_general_register_disappearing_link(&s->weak, token) != GC_SUCCESS) {
            GC_free(s);
            uv_mutex_unlock(&shutdown_lock);
            return false;
        }
#ifdef NOVA_LAZY
        int replay = 0;
        if (!shutdown_installed && !lazy_activate(&replay)) {
            GC_unregister_disappearing_link(&s->weak);
            GC_free(s);
            uv_mutex_unlock(&shutdown_lock);
            if (replay) raise(replay);
            return false;
        }
#endif
        s->next = subscriptions;
        subscriptions = s;
    }
    uv_mutex_unlock(&shutdown_lock);
    if (sig) deliver_token(token, sig);
    return true;
#else
    (void)token;
    return false;
#endif
}

nova_int app_shutdown_reason(void) {
    return nova_aint_load(&shutdown_reason);
}

static NovaStopMode shutdown_stop(void* ctx) {
    nova_io_publish_cancel((NovaIoOutcome*)ctx);
    return NOVA_STOP_SYNC;
}

static nova_bool shutdown_settled(void* ctx) {
    return nova_io_settled((NovaIoOutcome*)ctx);
}

typedef struct {
    NovaRequestWait registration;
    NovaIoWaitNode node;
    NovaIoOutcome outcome;
} TokenWait;

static void token_ready(NovaRequestWait* entry) {
    TokenWait* w = (TokenWait*)entry;
    if (nova_io_publish_ready(&w->outcome)) nova_wait_wake(&w->node);
}

void nova_request_wait(NovaCancelToken* token) {
    NovaFiberQueue* scope = _nova_active_scope;
    int slot = _nova_active_slot;
    NovaFiberQueue* cancel = scope;
    mco_coro* co = mco_running();
    NovaSpawnCtxBase* base = co ? (NovaSpawnCtxBase*)mco_get_user_data(co) : NULL;
    if (base && base->_nova_parent_scope) cancel = (NovaFiberQueue*)base->_nova_parent_scope;
    int mark = nova_sched_wait_mark(scope, slot);
    if (nova_abool_load(&cancel->cancel_requested) ||
        nova_sched_wait_interrupted(scope, slot, mark)) {
        if (!nova_cancel_mask_active())
            nova_throw_cancel_reason(nova_str_from_cstr("scope cancelled"), nova_sched_wait_reason(cancel));
        return;
    }
    TokenWait w = {0};
    nova_io_outcome_init(&w.outcome);
    nova_mutex_lock(&token->_cancel_lock);
    if (nova_cancel_token_is_cancelled(token)) {
        nova_mutex_unlock(&token->_cancel_lock);
        return;
    }
    nova_wait_publish(&w.node);
    w.registration.notify = token_ready;
    w.registration.link = &token->request_waiters;
    w.registration.next = token->request_waiters;
    if (w.registration.next) w.registration.next->link = &w.registration.next;
    token->request_waiters = &w.registration;
    nova_mutex_unlock(&token->_cancel_lock);
#if defined(NOVA_SIGNAL_BACKEND)
    int ref = shutdown_installed && nova_current_loop() == nova_evloop();
    if (ref && shutdown_main_refs++ == 0) uv_ref((uv_handle_t*)&_sigint_handle);
#endif
    nova_sched_register_pending(scope, slot, &w.outcome, shutdown_stop);
    nova_sched_park_until(scope, slot, shutdown_settled, &w.outcome);
    nova_sched_unregister_pending(scope, slot);
    nova_mutex_lock(&token->_cancel_lock);
    nova_wait_retract(&w.node);
    *w.registration.link = w.registration.next;
    if (w.registration.next) w.registration.next->link = w.registration.link;
    nova_mutex_unlock(&token->_cancel_lock);
#if defined(NOVA_SIGNAL_BACKEND)
    if (ref && --shutdown_main_refs == 0) uv_unref((uv_handle_t*)&_sigint_handle);
#endif
    if (!nova_io_ready_won(&w.outcome) && !nova_cancel_mask_active()) nova_sched_note_set();
}

nova_int app_shutdown_wait(void) {
    NovaFiberQueue* scope = _nova_active_scope;
    int slot = _nova_active_slot;
#if defined(NOVA_SIGNAL_BACKEND)
    if (!scope || !shutdown_installed) return -95;
#else
    return -95;
#endif
    NovaFiberQueue* cancel = scope;
    mco_coro* co = mco_running();
    NovaSpawnCtxBase* base = co ? (NovaSpawnCtxBase*)mco_get_user_data(co) : NULL;
    if (base && base->_nova_parent_scope) cancel = (NovaFiberQueue*)base->_nova_parent_scope;
    int mark = nova_sched_wait_mark(scope, slot);
    if (nova_abool_load(&cancel->cancel_requested) ||
        nova_sched_wait_interrupted(scope, slot, mark)) {
        if (!nova_cancel_mask_active())
            nova_throw_cancel_reason(nova_str_from_cstr("scope cancelled"), nova_sched_wait_reason(cancel));
        return -1;
    }
    uv_mutex_lock(&shutdown_lock);
    nova_int previous = app_shutdown_reason();
    if (previous) {
        uv_mutex_unlock(&shutdown_lock);
        return previous;
    }
    ShutdownWait w = {0};
    nova_io_outcome_init(&w.outcome);
    int on_main = nova_current_loop() == nova_evloop();
    if (on_main && shutdown_main_refs++ == 0) uv_ref((uv_handle_t*)&_sigint_handle);
    nova_wait_publish(&w.node);
    w.next = shutdown_waiters;
    w.link = &shutdown_waiters;
    if (w.next) w.next->link = &w.next;
    shutdown_waiters = &w;
    uv_mutex_unlock(&shutdown_lock);
    nova_sched_register_pending(scope, slot, &w.outcome, shutdown_stop);
    nova_sched_park_until(scope, slot, shutdown_settled, &w.outcome);
    nova_sched_unregister_pending(scope, slot);
    uv_mutex_lock(&shutdown_lock);
    nova_wait_retract(&w.node);
    *w.link = w.next;
    if (w.next) w.next->link = w.link;
    if (on_main && --shutdown_main_refs == 0) uv_unref((uv_handle_t*)&_sigint_handle);
    uv_mutex_unlock(&shutdown_lock);
    if (nova_io_ready_won(&w.outcome)) return app_shutdown_reason();
    if (!nova_cancel_mask_active()) nova_sched_note_set();
    return -1;
}

static int         _sigint_installed = 0;
/* ── Plan 83.10.2 (2026-05-26): NovaDeferredCloseQueue impl ─────────
 *
 * These functions are the "per-queue" half of the deferred-close mechanism.
 * nova_loop_defer_close (the "routing" half) lives in runtime.c because it
 * needs access to _workers[] and _main_wake. */

void nova_close_queue_init(NovaDeferredCloseQueue* q) {
    if (!q) return;
    q->jobs  = NULL;
    q->count = 0;
    q->cap   = 0;
    nova_mutex_init(&q->mu);
}

void nova_close_queue_destroy(NovaDeferredCloseQueue* q) {
    if (!q) return;
    nova_mutex_lock(&q->mu);
    free(q->jobs);
    q->jobs  = NULL;
    q->count = 0;
    q->cap   = 0;
    nova_mutex_unlock(&q->mu);
    nova_mutex_destroy(&q->mu);
}

void nova_loop_drain_closes(NovaDeferredCloseQueue* q) {
    if (!q) return;
    /* Move jobs out under lock so producer can enqueue more in parallel.
     * Next uv_async wake will handle any jobs added during our drain. */
    nova_mutex_lock(&q->mu);
    int n = q->count;
    NovaDeferredCloseJob* batch = q->jobs;
    q->jobs  = NULL;
    q->count = 0;
    q->cap   = 0;
    nova_mutex_unlock(&q->mu);

    for (int i = 0; i < n; i++) {
        uv_close(batch[i].handle, batch[i].close_cb);
    }
    free(batch);
}

/* [M-183-net2-loop-affinity-cross-thread-op] fix: generic deferred-call
 * queue — same shape as NovaDeferredCloseQueue above, generalised to an
 * arbitrary fn(arg) so net.c can marshal a uv_read_start/uv_write/uv_accept/
 * uv_udp_send/uv_udp_recv_start issue call onto the loop-owning thread when
 * the calling fiber has been work-stolen since the handle was created. */
void nova_call_queue_init(NovaDeferredCallQueue* q) {
    if (!q) return;
    q->jobs  = NULL;
    q->count = 0;
    q->cap   = 0;
    nova_mutex_init(&q->mu);
}

void nova_call_queue_destroy(NovaDeferredCallQueue* q) {
    if (!q) return;
    nova_mutex_lock(&q->mu);
    free(q->jobs);
    q->jobs  = NULL;
    q->count = 0;
    q->cap   = 0;
    nova_mutex_unlock(&q->mu);
    nova_mutex_destroy(&q->mu);
}

void nova_loop_drain_calls(NovaDeferredCallQueue* q) {
    if (!q) return;
    /* Move jobs out under lock so producer can enqueue more in parallel
     * (mirrors nova_loop_drain_closes). */
    nova_mutex_lock(&q->mu);
    int n = q->count;
    NovaDeferredCallJob* batch = q->jobs;
    q->jobs  = NULL;
    q->count = 0;
    q->cap   = 0;
    nova_mutex_unlock(&q->mu);

    for (int i = 0; i < n; i++) {
        batch[i].fn(batch[i].arg);
    }
    free(batch);
}

void nova_evloop_install_sigint(struct NovaFiberQueue* main_scope) {
    if (_sigint_installed) return;
    if (!main_scope) return;
#ifdef NOVA_MANAGED_SHUTDOWN
#ifdef __linux__
    nova_aint_init(&shutdown_reason, 0);
    shutdown_waiters = NULL;
    shutdown_main_refs = 0;
    if (uv_mutex_init(&shutdown_lock) ||
        sigaction(SIGINT, NULL, &saved_int) || sigaction(SIGTERM, NULL, &saved_term) ||
        uv_signal_init(nova_evloop(), &_sigint_handle) ||
        uv_signal_init(nova_evloop(), &shutdown_term) ||
        uv_signal_start(&_sigint_handle, shutdown_signal, SIGINT) ||
        uv_signal_start(&shutdown_term, shutdown_signal, SIGTERM)) {
        fprintf(stderr, "nova: Unsupported: managed shutdown signal registration failed\n");
        exit(1);
    }
    uv_unref((uv_handle_t*)&_sigint_handle);
    uv_unref((uv_handle_t*)&shutdown_term);
    shutdown_installed = 1;
    _sigint_installed = 1;
    return;
#else
    fprintf(stderr, "nova: Unsupported: managed shutdown requires Linux\n");
    exit(1);
#endif
#endif
#ifdef NOVA_LAZY
    nova_aint_init(&shutdown_reason, 0);
    if (uv_mutex_init(&shutdown_lock)) return;
    if (uv_async_init(nova_evloop(), &lazy_wake, lazy_dispatch)) {
        uv_mutex_destroy(&shutdown_lock);
        return;
    }
    uv_unref((uv_handle_t*)&lazy_wake);
    lazy_prepared = 1;
#endif
    _sigint_installed = 1;
}
