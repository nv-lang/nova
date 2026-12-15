// SPDX-License-Identifier: MIT OR Apache-2.0
// D442 / D501. Run with real libuv, controlling only the order of the park,
// callback and cancellation. Build from the repository root:
// clang -DNOVA_USE_LIBUV -iquote compiler-codegen/nova_rt spec_tests/conformance/standalone/r2159_fs_wait.c -luv -o probe
#ifdef NDEBUG
#error This test requires assertions
#endif
#include "fs.h"
#include "io_wait.h"
#include <assert.h>
#include <setjmp.h>

static NovaFiberQueue scope_for_test;
static int released, cleaned;
static void cleanup(uv_fs_t* req) {
    ++cleaned;
    uv_fs_req_cleanup(req);
}
#undef _nova_active_scope
#undef _nova_active_slot
#define _nova_active_scope (&scope_for_test)
#define _nova_active_slot (-1)
#define mco_running() NULL
#define mco_get_user_data(c) NULL
#define nova_current_loop() uv_default_loop()
#define nova_sched_wait_mark(...) 0
#define nova_sched_wait_interrupted(...) false
#define nova_sched_register_pending(...) ((void)0)
#define nova_sched_unregister_pending(...) ((void)0)
#define nova_sched_park_until(q, i, pred, ctx) uv_run(uv_default_loop(), UV_RUN_DEFAULT)
#define nova_wait_publish(w) ((void)0)
#define nova_wait_retract(w) ((void)0)
#define nova_wait_wake(w) ((void)0)
#define nova_alloc(n) calloc(1, n)
#define nova_alloc_uncollectable(n) calloc(1, n)
#define nova_free_uncollectable(p) (++released, free(p))
#define nova_cancel_mask_active() 0
#define nova_sched_note_set() abort()
#define nova_sched_wait_cancelled(q) abort()
#define nova_sched_wait_interrupt_note(...) ((void)0)
#define uv_fs_req_cleanup(req) cleanup(req)
#include "fs.c"
#undef uv_fs_req_cleanup

int main(void) {
    nova_int result = fs_open((const uint8_t*)__FILE__, 1, 0);
    assert(result >= 0);
    uv_fs_t close_req;
    assert(uv_fs_close(NULL, &close_req, (uv_file)result, NULL) == 0);
    uv_fs_req_cleanup(&close_req);
    assert(uv_loop_close(uv_default_loop()) == 0);
    printf("released=%d cleanup=%d\n", released, cleaned);
    return released != 1 || cleaned != 1;
}
