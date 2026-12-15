// SPDX-License-Identifier: MIT OR Apache-2.0
// #2316. Drive real libuv on one thread. Replace the park so cancellation
// can be published on either side of completion before the owner resumes.
// From the repo root, with libuv on the compiler and linker search paths:
// clang -O2 -DNOVA_USE_LIBUV -iquote compiler-codegen/nova_rt spec_tests/conformance/standalone/m2316_tcp_connect.c -luv -o probe
// On Windows use the libuv import library and add -lws2_32.
#ifdef NDEBUG
#error This test requires assertions
#endif
#include "net.h"
#include "io_wait.h"
#include "timer_start.h"
#include <assert.h>

static NovaFiberQueue scope_for_test;
static void park(nova_bool (*ready)(void*), void* ctx);
#undef _nova_active_scope
#undef _nova_active_slot
#define _nova_active_scope (&scope_for_test)
#define _nova_active_slot (-1)
#define mco_running() NULL
#define mco_get_user_data(c) NULL
#define nova_current_loop() uv_default_loop()
#define nova_sched_note_set() ((void)0)
#define nova_sched_wait_interrupt_note(...) ((void)0)
#define nova_sched_wait_mark(...) 0
#define nova_sched_register_pending(...) ((void)0)
#define nova_sched_unregister_pending(...) ((void)0)
#define nova_sched_park_until(q, i, pred, ctx) park(pred, ctx)
#define nova_wait_publish(w) ((void)0)
#define nova_wait_retract(w) ((void)0)
#define nova_wait_wake(w) ((void)0)
#define nova_loop_defer_close(loop, h, cb) uv_close(h, cb)
#define nova_loop_defer_call(loop, fn, arg) fn(arg)
#define nova_alloc(n) calloc(1, n)
#define nova_alloc_uncollectable(n) calloc(1, n)
#define nova_free_uncollectable(p) free(p)
#include "net.c"

static enum { NORMAL, CANCEL_PENDING, CANCEL_FIRST, READY_FIRST } mode;
static int parks;

static void park(nova_bool (*ready)(void*), void* ctx) {
    ++parks;
    if (mode == CANCEL_PENDING || mode == CANCEL_FIRST) {
        _nn2_stream_stop_cb(ctx);
        if (mode == CANCEL_FIRST) uv_run(uv_default_loop(), UV_RUN_DEFAULT);
    }
    while (!ready(ctx)) uv_run(uv_default_loop(), UV_RUN_ONCE);
    if (mode == READY_FIRST) _nn2_stream_stop_cb(ctx);
}

static void count_tcp(uv_handle_t* h, void* arg) {
    if (h->type == UV_TCP) ++*(int*)arg;
}

static int tcp_handles(void) {
    int n = 0;
    uv_run(uv_default_loop(), UV_RUN_DEFAULT);
    uv_walk(uv_default_loop(), count_tcp, &n);
    return n;
}

int main(void) {
    uv_tcp_t guard;
    struct sockaddr_in addr;
    int len = sizeof(addr);
    assert(!uv_tcp_init(uv_default_loop(), &guard));
    assert(!uv_ip4_addr("127.0.0.1", 0, &addr));
    assert(!uv_tcp_bind(&guard, (struct sockaddr*)&addr, 0));
    assert(!uv_tcp_getsockname(&guard, (struct sockaddr*)&addr, &len));
    NovaNetAddr target = {{127,0,0,1}, ntohs(addr.sin_port), 4};
    int before = tcp_handles();
    nova_int err;
    for (int i = 0; i < 8; ++i) {
        assert(!net_tcp_connect(&target, &err));
        assert(err == UV_ECONNREFUSED);
    }
    assert(parks == 8);
    int after = tcp_handles();
    fprintf(stderr, "TCP handles after 8 async refusals: %d -> %d\n", before, after);
    assert(after == before);
    mode = CANCEL_PENDING;
    assert(!net_tcp_connect(&target, &err) && err == UV_ECANCELED);
    assert(tcp_handles() == before);
    mode = CANCEL_FIRST;
    assert(!net_tcp_connect(&target, &err) && err == UV_ECANCELED);
    assert(tcp_handles() == before);
    mode = READY_FIRST;
    assert(!net_tcp_connect(&target, &err) && err == UV_ECONNREFUSED);
    assert(tcp_handles() == before);
    assert(parks == 11);
    uv_close((uv_handle_t*)&guard, NULL);
    assert(tcp_handles() == 0);
    mode = NORMAL;
    target.port = 0;
    void* listener = net_tcp_listen(&target, 1, &err);
    assert(listener && !err);
    net_listener_local_addr(listener, &target);
    mode = READY_FIRST;  // A late stop must not take ownership from the caller.
    void* client = net_tcp_connect(&target, &err);
    assert(client && !err);
    mode = NORMAL;
    void* peer = net_tcp_accept(listener, &err);
    assert(peer && !err);
    uint8_t byte = 0;
    assert(net_tcp_write(client, (const uint8_t*)"x", 1) == 1);
    assert(net_tcp_read(peer, &byte, 1) == 1 && byte == 'x');
    assert(net_tcp_write(peer, (const uint8_t*)"y", 1) == 1);
    assert(net_tcp_read(client, &byte, 1) == 1 && byte == 'y');
    net_tcp_close(client);
    net_tcp_close(peer);
    net_listener_close(listener);
    assert(tcp_handles() == 0);
    return uv_loop_close(uv_default_loop());
}
