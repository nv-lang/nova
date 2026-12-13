/* SPDX-License-Identifier: MIT OR Apache-2.0
 * Exercise the real join-yield helper before a coroutine yields. With no
 * active uv timer, only the helper's explicit check can fire this state.
 */
#include "nova_rt/nova_rt.h"
#include <stdio.h>
#include <stdlib.h>

/* A generated Nova main normally provides these runtime bench globals. */
NOVA_BENCH_STATE_DEFINE

static NovaIdleDumpState idle;

static void join_entry(mco_coro* co) {
    (void)co;
    nova_join_yield_to_resumer(&idle);
}

int main(void) {
    uv_loop_t loop;
    if (uv_loop_init(&loop) != 0) return 2;
    _nova_current_loop = &loop;
    const char* opt = getenv("NOVA_WATCHDOG_DUMP_IDLE_SECS");
    const int enabled = opt && opt[0] == '1';
    idle.last_progress_ns = uv_hrtime() - 2000000000ULL;
    idle.last_alive = 1;
    idle.secs = enabled ? 1 : 0;
    idle.fired = 0;
    idle.armed = 1;
    idle.prev = NULL;
    if (_nova_idledump_timer_started) return 3;
    mco_desc d = mco_desc_init(join_entry, 64 * 1024);
    mco_coro* co = NULL;
    if (mco_create(&co, &d) != MCO_SUCCESS) return 4;
    if (mco_resume(co) != MCO_SUCCESS) return 5;
    if (mco_status(co) != MCO_SUSPENDED) return 6;
    /* This is the first return to the resumer: the check ran before yield. */
    if (idle.fired != enabled) return 7;
    if (_nova_idledump_timer_started) return 8;
    if (mco_resume(co) != MCO_SUCCESS) return 9;
    if (mco_status(co) != MCO_DEAD) return 10;
    if (mco_destroy(co) != MCO_SUCCESS) return 11;
    if (uv_loop_close(&loop) != 0) return 12;
    _nova_current_loop = NULL;
    puts("idle join-yield check complete");
    return 0;
}
