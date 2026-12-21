// SPDX-License-Identifier: MIT OR Apache-2.0
#include "nova_rt/nova_rt.h"
#include "nova_rt/vela_runq.h"
#include <assert.h>
#include <dirent.h>
#include <sys/syscall.h>
#include <unistd.h>
static long origin, owner_tid;
static NovaRunq source;
static NovaSpawnCtxBase free_ctx;
static void free_entry(mco_coro *co) {
    assert(syscall(SYS_gettid) == origin);
    nova_fiber_yield();
    assert(syscall(SYS_gettid) == owner_tid);
    assert(nova_current_loop() != nova_evloop());
}
static void start_free_fiber(void) {
    mco_desc desc = _NOVA_MCO_DESC_INIT(free_entry);
    desc.user_data = &free_ctx;
    mco_coro *co = NULL;
    assert(mco_create(&co, &desc) == MCO_SUCCESS);
    nova_fiber_post_create(co);
    _nova_gc_add_fiber_roots(co);
    NovaResumeOutcome first = nova_resume_fiber(co, NULL, NULL, NULL);
    assert(first.owned && !first.dead && !first.parked);
    nova_fiber_state_store(co, NOVA_FIBER_STATE_IDLE);  // Scheduler releases a yielded fiber.
    NovaGlobalRunq overflow;
    nova_runq_init(&source);
    nova_globrunq_init(&overflow);
    nova_runq_put(&source, &overflow, co);
}
static void steal_free_fiber(void) {
    NovaRunq dest;
    nova_runq_init(&dest);
    mco_coro *co = nova_runq_steal(&dest, &source);
    assert(co);
    NovaResumeOutcome last = nova_resume_fiber(co, NULL, NULL, NULL);
    assert(last.owned && last.dead);
    _nova_gc_remove_fiber_roots(co);
    mco_destroy(co);
}

static NovaOwnerTicket previous;
static int visits, cancels;
static uv_timer_t cancel_event;
static void cancel_wait(uv_timer_t *h) {
    nova_cancel_token_cancel(h->data);
    uv_close((uv_handle_t*)h, NULL);
}
static void probe_entry(mco_coro *co) {
    long tid = syscall(SYS_gettid);
    assert(tid == owner_tid);
    int id = nova_owner_generation(mco_get_user_data(co));
    NovaOwnerTicket first = nova_owner_arm(id);
    assert(nova_owner_notify(first));
    NovaOwnerTicket wrong = first;
    ++wrong.slot;
    assert(!nova_owner_notify(wrong));
    if (previous.generation) {
        assert(previous.slot == first.slot && previous.wait == first.wait);
        assert(previous.generation != first.generation);
        assert(!nova_owner_notify(previous));
    }
    NovaOwnerTicket overlapping = nova_owner_arm(id);
    assert(nova_owner_notify(first));
    assert(nova_owner_notify(overlapping));
    nova_owner_disarm(overlapping);
    assert(!nova_owner_notify(overlapping));
    assert(nova_owner_notify(first));
    previous = first;
    nova_owner_disarm(first);
    assert(!nova_owner_notify(first));
    NovaOwnerTicket next = nova_owner_arm(id);
    assert(!nova_owner_notify(first));
    nova_owner_disarm(next);
    for (int i=0; i<5; ++i) {
        nova_fiber_yield();
        assert(tid == syscall(SYS_gettid));
        time_sleep_ms(4);
        assert(tid == syscall(SYS_gettid));
    }
    NovaCancelToken *token = nova_cancel_token_new();
    nova_cancel_token_bind(token, _nova_active_scope);
    assert(!uv_timer_init(nova_current_loop(), &cancel_event));
    cancel_event.data = token;
    assert(!uv_timer_start(&cancel_event, cancel_wait, 5, 0));
    NovaFailFrame frame;
    nova_fail_push(&frame);
    if (!setjmp(frame.jmp)) {
        time_sleep_ms(60000);
        abort();
    }
    nova_fail_pop();
    assert(frame.error_kind == NOVA_THROW_CANCEL);
    assert(tid == syscall(SYS_gettid));
    nova_cancel_token_unbind(token);
    assert(!token->bound_scope);
    ++cancels;
    ++visits;
}
static void run_probe(bool main_thread) {
    NovaFiberQueue q;
    nova_scope_init(&q);
    NovaSpawnCtxBase *root = nova_alloc(sizeof(*root));
    root->_nova_worker_slot = root->_nova_parent_slot = -1;
    nova_owner_enter(root, main_thread);
    nova_fiber_spawn_into(&q, probe_entry, root);
    nova_supervised_run(&q);
    uv_run(nova_current_loop(), UV_RUN_NOWAIT);
    nova_owner_leave();
    assert(!nova_owner_notify(previous));
}
static void run_dedicated(void *unused) {
    nova_gc_register_my_thread();
    uv_loop_t loop;
    assert(!uv_loop_init(&loop));
    _nova_current_loop = &loop;
    owner_tid = syscall(SYS_gettid);
    assert(origin != owner_tid);
    steal_free_fiber();
    previous = (NovaOwnerTicket){0};
    for (int i=0; i<3; ++i) run_probe(false);
    uv_run(&loop, UV_RUN_DEFAULT);
    assert(!uv_loop_close(&loop));
    _nova_current_loop = NULL;
    nova_gc_unregister_my_thread();
}
// Exercise the same worker scope and sweep protocol as an ordinary spawn.
// The second child must be able to run while the first pin sleeps.
static nova_atomic_int entered;
static nova_atomic_int finished;
static int thread_count(void) {
    DIR *dir = opendir("/proc/self/task");
    assert(dir);
    int count = 0;
    struct dirent *entry;
    while ((entry = readdir(dir))) if (entry->d_name[0] != '.') ++count;
    closedir(dir);
    return count;
}
static void sample_yields(const char *phase) {
    long start_tid = syscall(SYS_gettid);
    int threads = thread_count();
    uint64_t start = uv_hrtime();
    int moved = 0;
    long tid = start_tid;
    for (int i = 0; i < 32; ++i) {
        nova_fiber_yield();
        long next = syscall(SYS_gettid);
        if (next != tid) ++moved;
        tid = next;
    }
    uint64_t latency = (uv_hrtime() - start) / 32;
    fprintf(stderr, "phase=%s tid=%ld threads=%d yield_ns=%llu moves=%d\n",
            phase, start_tid, threads, (unsigned long long)latency, moved);
    if (!strcmp(phase, "pinned")) assert(moved == 0);
}
static void fail_constructor(void) {
    NovaFailFrame frame;
    nova_fail_push(&frame);
    if (!setjmp(frame.jmp)) {
        NovaFailFrame *guard = nova_pin_begin();
        assert(guard == &frame);
        NOVA_THROW("constructor failed");
        abort();
    }
    nova_fail_pop();
    assert(!frame.pending_pins);
}

static void pinned_worker(mco_coro *co) {
    NovaSpawnCtxBase *ctx = mco_get_user_data(co);
    _nova_active_slot = nova_scope_alloc_slot(_nova_active_scope, co);
    ctx->_nova_worker_slot = _nova_active_slot;
    ctx->_nova_fiber_scope = _nova_active_scope;
    assert(_nova_active_slot >= 0);
    assert(nova_runtime_current_worker_id() >= 0);
    sample_yields("before");
    long tid = syscall(SYS_gettid);
    assert(tid != origin && !nova_owner_generation(ctx));
    fail_constructor();
    assert(!nova_owner_generation(ctx));
    NovaFailFrame stable;
    nova_fail_push(&stable);
    nova_pin_commit(nova_pin_begin());
    nova_fail_pop();
    int generation = nova_owner_generation(ctx);
    assert(generation > 0);
    fail_constructor();
    assert(nova_owner_generation(ctx) == generation);
    nova_pin_current(true);
    sample_yields("pinned");
    nova_aint_inc(&entered);
    while (nova_aint_load(&entered) != 2) time_sleep_ms(1);
    nova_pin_cleaned();
    assert(nova_owner_generation(ctx) == generation);
    nova_fiber_yield();
    time_sleep_ms(2);
    assert(syscall(SYS_gettid) == tid);
    assert(nova_owner_generation(ctx) == generation);
    nova_pin_cleaned();
    assert(!nova_owner_generation(ctx));
    sample_yields("after");
    nova_aint_inc(&finished);
    nova_scope_free_slot(_nova_active_scope, ctx->_nova_worker_slot);
    _nova_active_slot = ctx->_nova_worker_slot = -1;
    nova_aint_inc(&ctx->_nova_parent_scope->pending_sweeps);
    nova_aint_fetch_sub_release(&ctx->_nova_parent_scope->pending_remote);
    nova_runtime_signal_main();
}

static void probe_pins(void) {
    NovaFiberQueue q;
    nova_scope_init(&q);
    for (int i = 0; i < 2; ++i) {
        NovaSpawnCtxBase *ctx = nova_spawn_pool_acquire(sizeof(*ctx));
        ctx->_nova_parent_scope = &q;
        ctx->_nova_worker_slot = ctx->_nova_parent_slot = -1;
        nova_runtime_spawn_into(&q, pinned_worker, ctx);
    }
    nova_supervised_run(&q);
    assert(nova_aint_load(&finished) == 2);
}

static char outer_key, inner_key;
static int attempts, close_order;
static void slot_drop(void *ptr) {
    close_order = close_order * 10 + *(int *)ptr;
}
static void init_inner(void *value) { *(int *)value = 2; }
static void init_outer(void *value) {
    if (!attempts++)
        (void)nova_thread_slot(&outer_key, sizeof(int), init_outer, slot_drop);
    int *inner = nova_thread_slot(&inner_key, sizeof(int), init_inner, slot_drop);
    assert(*inner == 2);
    *(int *)value = 1;
}

static void probe_slots(void) {
    NovaFailFrame frame;
    nova_fail_push(&frame);
    if (!setjmp(frame.jmp)) {
        (void)nova_thread_slot(&outer_key, sizeof(int), init_outer, slot_drop);
        abort();
    }
    nova_fail_pop();
    assert(attempts == 1 && !close_order);
    int *a = nova_thread_slot(&outer_key, sizeof(int), init_outer, slot_drop);
    int *b = nova_thread_slot(&outer_key, sizeof(int), init_outer, slot_drop);
    assert(a == b && *a == 1 && attempts == 2);
    nova_thread_slots_close();
    nova_thread_slots_close();
    assert(close_order == 12);
}

// Real C callbacks. uv_walk is synchronous, work has no usable owner
// proof, and after_work runs on the native thread driving this loop.
typedef struct {
    uv_loop_t loop;
    uv_timer_t timer;
    uv_work_t work;
    int generation;
    int visits;
} CallbackProbe;

static void inspect_handle(uv_handle_t *handle, void *arg) {
    CallbackProbe *test = arg;
    assert(nova_owner_is_current(test->generation));
    assert(uv_handle_get_loop(handle) == &test->loop);
    ++test->visits;
}

static void foreign_work(uv_work_t *work) {
    CallbackProbe *test = work->data;
    assert(!nova_owner_is_current(test->generation));
    assert(!nova_owner_is_current(0));
    assert(syscall(SYS_gettid) != origin);
}

static void work_completed(uv_work_t *work, int status) {
    CallbackProbe *test = work->data;
    assert(!status && nova_owner_is_current(test->generation));
    assert(syscall(SYS_gettid) == origin);
    ++test->visits;
    uv_close((uv_handle_t *)&test->timer, NULL);
}

static void probe_callbacks(void) {
    CallbackProbe test = {0};
    NovaSpawnCtxBase root = {0};
    nova_owner_enter(&root, true);
    test.generation = nova_owner_generation(&root);
    assert(!uv_loop_init(&test.loop));
    assert(!uv_timer_init(&test.loop, &test.timer));
    uv_walk(&test.loop, inspect_handle, &test);
    assert(test.visits == 1);
    test.work.data = &test;
    assert(!uv_queue_work(&test.loop, &test.work, foreign_work, work_completed));
    uv_run(&test.loop, UV_RUN_DEFAULT);
    assert(test.visits == 2);
    assert(!uv_loop_close(&test.loop));
    nova_owner_leave();
    assert(!nova_owner_is_current(test.generation));
}

static void owner_test(void) {
    origin = owner_tid = syscall(SYS_gettid);
    run_probe(true);
    start_free_fiber();
    uv_thread_t th;
    assert(!uv_thread_create(&th,run_dedicated,NULL));
    assert(!uv_thread_join(&th));
    assert(visits == 4 && cancels == 4);
    probe_pins();
    probe_slots();
    probe_callbacks();
    fprintf(stderr,"main=%ld owner=%ld visits=%d\n",origin,owner_tid,visits);
}
static void register_effects(void) {}
int main(void) {
    nova_gc_init();
    _nova_register_effects_fn = register_effects;
    nova_runtime_auto_arm();
    nova_evloop_init();
    owner_test();
    nova_runtime_shutdown();
    nova_evloop_close();
}
