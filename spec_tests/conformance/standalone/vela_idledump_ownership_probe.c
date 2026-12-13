/* SPDX-License-Identifier: MIT OR Apache-2.0
 * Deterministic C companion: exercise the real header helpers and minicoro.
 * Link against a freshly rebuilt runtime archive from the SAME tree/headers.
 * Modes: cross, native, nested, migration, reuse. Run each with the idle
 * diagnostic option absent and set to 1. No Canopus target or watchpoints.
 */
#include "nova_rt/nova_rt.h"
#include <stdio.h>
#include <string.h>
#include <stdatomic.h>

/* A generated Nova main normally provides these runtime bench globals. */
NOVA_BENCH_STATE_DEFINE

static _Atomic int failures;
static const char* mode;
static mco_coro* child;
static _Atomic int checks;
#define CHECK(c, text) do { atomic_fetch_add_explicit(&checks, 1, memory_order_relaxed); if (!(c)) { atomic_fetch_add_explicit(&failures, 1, memory_order_relaxed); \
    fprintf(stderr, "FAIL %s: %s\n", mode, text); } } while (0)

static void child_entry(mco_coro* co) {
    (void)co;
    NovaIdleDumpState b = {0, -1, -1, 0, 0, NULL};
    _nova_idledump_arm(&b);
    CHECK(b.prev == NULL, "child must not inherit another coroutine/native chain");
    _nova_idledump_touch(99);
    CHECK(b.last_alive == 99, "child touch owns child state");
    _nova_idledump_disarm(&b);
}

static void parent_entry(mco_coro* co) {
    NovaIdleDumpState a = {0, -1, -1, 0, 0, NULL};
    _nova_idledump_arm(&a);
    CHECK(a.prev == NULL, "fresh coroutine must have an empty chain");
    _nova_idledump_touch(11);
    CHECK(a.last_alive == 11, "initial touch");
    if (strcmp(mode, "nested") == 0) {
        CHECK(mco_resume(child) == MCO_SUCCESS, "nested raw resume");
        _nova_idledump_touch(12);
        CHECK(a.last_alive == 12, "nested resume restores parent ownership");
    }
    CHECK(mco_yield(co) == MCO_SUCCESS, "parent yields");
    CHECK(a.last_alive == (strcmp(mode, "nested") == 0 ? 12 : 11),
          "foreign/native join must not overwrite a suspended frame");
    _nova_idledump_touch(42);
    CHECK(a.last_alive == 42, "touch follows coroutine on resume/migration");
    if (strcmp(mode, "migration") == 0 && a.secs > 0) {
        CHECK(_nova_idledump_timer_started, "already-read option starts timer on destination loop");
    }
    NovaIdleDumpState inner = {0, -1, -1, 0, 0, NULL};
    _nova_idledump_arm(&inner);
    CHECK(inner.prev == &a, "same-coroutine nested chain is LIFO");
    _nova_idledump_touch(7);
    _nova_idledump_disarm(&inner);
    _nova_idledump_touch(43);
    CHECK(a.last_alive == 43, "disarm restores enclosing join");
    _nova_idledump_disarm(&a);
}

static void fresh_entry(mco_coro* co) {
    (void)co;
    NovaIdleDumpState fresh = {0, -1, -1, 0, 0, NULL};
    _nova_idledump_arm(&fresh);
    CHECK(fresh.prev == NULL, "same allocation reinit has no previous occupant chain");
    _nova_idledump_touch(5);
    CHECK(fresh.last_alive == 5, "fresh occupant touch");
    _nova_idledump_disarm(&fresh);
}

static void migrate(void* arg) {
    uv_loop_t loop;
    CHECK(uv_loop_init(&loop) == 0, "destination loop init");
    _nova_current_loop = &loop;
    CHECK(mco_resume((mco_coro*)arg) == MCO_SUCCESS, "destination raw resume");
    if (_nova_idledump_timer_started) {
        CHECK(_nova_idledump_timer.loop == &loop, "timer belongs to destination loop");
    }
    _nova_idledump_thread_exit();
    CHECK(!_nova_idledump_timer_started, "destination timer start/close symmetry");
    CHECK(uv_loop_close(&loop) == 0, "destination timer closed before loop teardown");
    _nova_current_loop = NULL;
}

int main(int argc, char** argv) {
    if (argc != 2) return 2;
    mode = argv[1];
    if (strcmp(mode, "cross") && strcmp(mode, "native") && strcmp(mode, "nested")
        && strcmp(mode, "migration") && strcmp(mode, "reuse")) return 2;
    uv_loop_t loop;
    CHECK(uv_loop_init(&loop) == 0, "native loop init");
    _nova_current_loop = &loop;
    NovaIdleDumpState native = {0, -1, -1, 0, 0, NULL};
    if (strcmp(mode, "native") == 0) {
        _nova_idledump_arm(&native);
        _nova_idledump_touch(90);
    }
    mco_desc cd = mco_desc_init(child_entry, 64 * 1024);
    CHECK(mco_create(&child, &cd) == MCO_SUCCESS, "child create");
    mco_desc pd = mco_desc_init(parent_entry, 64 * 1024);
    mco_coro* parent = NULL;
    CHECK(mco_create(&parent, &pd) == MCO_SUCCESS, "parent create");
    CHECK(mco_resume(parent) == MCO_SUCCESS, "parent initial raw resume");
    if (strcmp(mode, "cross") == 0) {
        CHECK(mco_resume(child) == MCO_SUCCESS, "sibling raw resume");
        _nova_idledump_touch(31); /* No native join: must not touch parked parent. */
    }
    if (strcmp(mode, "native") == 0) {
        _nova_idledump_touch(91);
        CHECK(native.last_alive == 91, "native resumer keeps its own join");
    }
    if (strcmp(mode, "migration") == 0) {
        uv_thread_t thread;
        int rc = uv_thread_create(&thread, migrate, parent);
        CHECK(rc == 0, "migration thread create");
        if (rc == 0) CHECK(uv_thread_join(&thread) == 0, "migration thread join");
    } else {
        CHECK(mco_resume(parent) == MCO_SUCCESS, "parent resumed");
    }
    CHECK(mco_status(parent) == MCO_DEAD, "parent completed");
    if (strcmp(mode, "reuse") == 0) {
        CHECK(mco_uninit(parent) == MCO_SUCCESS, "uninit");
        pd.func = fresh_entry;
        CHECK(mco_init(parent, &pd) == MCO_SUCCESS, "reinit SAME allocation");
        CHECK(mco_resume(parent) == MCO_SUCCESS, "fresh occupant resume");
    }
    CHECK(mco_destroy(parent) == MCO_SUCCESS, "parent destroy");
    CHECK(mco_destroy(child) == MCO_SUCCESS, "child destroy");
    if (strcmp(mode, "native") == 0) _nova_idledump_disarm(&native);
    _nova_idledump_thread_exit();
    CHECK(uv_loop_close(&loop) == 0, "native timer closed before loop teardown");
    _nova_current_loop = NULL;
    printf("idle ownership %s: checks=%d failures=%d\n", mode, atomic_load(&checks), atomic_load(&failures));
    return atomic_load(&failures) ? 1 : 0;
}
