// SPDX-License-Identifier: MIT OR Apache-2.0
// Linux, link with --wrap=uv_timer_start and omit driver.c from the source list.
#include "nova_rt/driver.c"
#include <assert.h>

static int attempts;

int __wrap_uv_timer_start(uv_timer_t *timer, uv_timer_cb cb, uint64_t ms, uint64_t repeat) {
    ++attempts;
    return UV_EINVAL;
}

int main(void) {
    NovaSleepState st = {0};
    NovaFiberQueue scope = {0};
    st.cancel_scope = &scope;
    assert(!uv_loop_init(&_nova_driver.loop));
    _nova_driver_handle_arm_sleep(&st, 10);
    assert(attempts == 1);
    // The sleep frame contains the handle. It cannot be released before close.
    assert(nova_aint_load(&st.stage) != NOVA_SLEEP_DRV_CLOSED);
    assert(uv_is_closing((uv_handle_t*)&st.timer));
    nova_aint_init(&scope.pending_driver_jobs, 1);
    _nova_driver_handle_cancel_scope(&scope);
    assert(!nova_aint_load(&scope.pending_driver_jobs));
    assert(nova_aint_load(&st.stage) != NOVA_SLEEP_DRV_CLOSED);
    assert(!uv_run(&_nova_driver.loop, UV_RUN_DEFAULT));
    assert(nova_aint_load(&st.stage) == NOVA_SLEEP_DRV_CLOSED);
    assert(!scope.armed_sleeps_head);
    assert(!uv_loop_close(&_nova_driver.loop));
}
