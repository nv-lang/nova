// SPDX-License-Identifier: MIT OR Apache-2.0
#include <uv.h>
#include <stdio.h>
#include <stdlib.h>

#if defined(NOVA_PROBE_NO_HIGHRES) || defined(NOVA_PROBE_EVENT_FAILURE) || \
    defined(NOVA_PROBE_THREAD_FAILURE)
#define NOVA_PROBE_INIT_FAILURE
#endif

#if defined(NOVA_PROBE_INIT_FAILURE) || defined(NOVA_PROBE_ARM_FAILURE) || \
    defined(NOVA_PROBE_CANCEL_FAILURE)
#define NOVA_PROBE_FALLBACK
static BOOL injected;
#endif

#if defined(NOVA_PROBE_NO_HIGHRES)
static HANDLE WINAPI reject_highres(LPSECURITY_ATTRIBUTES attrs, LPCWSTR name,
                                    DWORD flags, DWORD access) {
    (void)attrs;
    (void)name;
    (void)flags;
    (void)access;
    injected = TRUE;
    SetLastError(ERROR_INVALID_PARAMETER);
    return NULL;
}
#define CreateWaitableTimerExW reject_highres
#elif defined(NOVA_PROBE_EVENT_FAILURE)
static HANDLE WINAPI reject_event(LPSECURITY_ATTRIBUTES attrs, BOOL manual_reset,
                                  BOOL initial_state, LPCWSTR name) {
    (void)attrs;
    (void)manual_reset;
    (void)initial_state;
    (void)name;
    injected = TRUE;
    SetLastError(ERROR_NOT_ENOUGH_MEMORY);
    return NULL;
}
#define CreateEventW reject_event
#elif defined(NOVA_PROBE_THREAD_FAILURE)
static int reject_thread(uv_thread_t* thread, uv_thread_cb entry, void* arg) {
    (void)thread;
    (void)entry;
    (void)arg;
    injected = TRUE;
    return UV_EAGAIN;
}
#define uv_thread_create reject_thread
#elif defined(NOVA_PROBE_ARM_FAILURE)
static BOOL WINAPI reject_arm(HANDLE timer, const LARGE_INTEGER* due, LONG period,
                              PTIMERAPCROUTINE callback, LPVOID context, BOOL resume) {
    (void)timer;
    (void)due;
    (void)period;
    (void)callback;
    (void)context;
    (void)resume;
    injected = TRUE;
    SetLastError(ERROR_INVALID_PARAMETER);
    return FALSE;
}
#define SetWaitableTimer reject_arm
#elif defined(NOVA_PROBE_CANCEL_FAILURE)
static BOOL WINAPI reject_cancel(HANDLE timer) {
    (void)timer;
    injected = TRUE;
    SetLastError(ERROR_INVALID_HANDLE);
    return FALSE;
}
#define CancelWaitableTimer reject_cancel
#endif

#include "../../../../compiler-codegen/nova_rt/driver_win_timer.h"

// The injected event failure applies only to the production stop event.
#ifdef NOVA_PROBE_EVENT_FAILURE
#undef CreateEventW
#endif

static HANDLE wake_event;

static void wake(void) {
    SetEvent(wake_event);
}

static void require(BOOL ok, const char* message) {
    if (!ok) {
        fprintf(stderr, "%s\n", message);
        exit(1);
    }
}

#ifdef NOVA_PROBE_FALLBACK
typedef struct {
    uv_thread_t owner;
    unsigned callbacks;
} ControlTimer;

static void control_timer_fired(uv_timer_t* handle) {
    ControlTimer* control = handle->data;
    uv_thread_t current = uv_thread_self();
    require(uv_thread_equal(&control->owner, &current),
            "The control callback ran outside the libuv loop owner");
    control->callbacks++;
    uv_close((uv_handle_t*)handle, NULL);
}

static void check_fallback_poll(void) {
    uv_loop_t loop;
    uv_timer_t handle;
    ControlTimer control = {uv_thread_self(), 0};
    require(uv_loop_init(&loop) == 0, "Cannot initialize the control loop");
    require(uv_timer_init(&loop, &handle) == 0, "Cannot initialize the control timer");
    handle.data = &control;
    uv_update_time(&loop);
    require(uv_timer_start(&handle, control_timer_fired, 10, 0) == 0,
            "Cannot start the control timer");
    require(uv_run(&loop, UV_RUN_DEFAULT) == 0, "The control loop did not drain");
    require(control.callbacks == 1, "The fallback poll must dispatch the control callback once");
    require(uv_loop_close(&loop) == 0, "The control loop retained a handle");
    puts("driver fallback poll ok");
}
#else
static void expect_wake(void) {
    require(WaitForSingleObject(wake_event, 5000) == WAIT_OBJECT_0,
            "The poll timer did not publish a wake");
}
#endif

int main(void) {
    NovaDriverWinTimer timer = {0};
    wake_event = CreateEventW(NULL, FALSE, FALSE, NULL);
    require(wake_event != NULL, "Cannot create probe event");
    _nova_driver_win_timer_init(&timer, wake);
#ifndef NOVA_PROBE_INIT_FAILURE
    require(timer.timer != NULL, "This probe needs Windows high-resolution timers");
#endif
#ifdef NOVA_PROBE_FALLBACK
#if defined(NOVA_PROBE_ARM_FAILURE)
    _nova_driver_win_timer_arm(&timer, 1);
#elif defined(NOVA_PROBE_CANCEL_FAILURE)
    _nova_driver_win_timer_arm(&timer, 60000);
    require(timer.timer != NULL, "Cannot arm timer before injecting cancellation failure");
    _nova_driver_win_timer_cancel(&timer);
#endif
    require(injected, "The configured failure was not reached");
    require(timer.timer == NULL, "The failed operation must leave the fallback active");
    _nova_driver_win_timer_arm(&timer, 1);
    _nova_driver_win_timer_cancel(&timer);
    check_fallback_poll();
#else
    _nova_driver_win_timer_arm(&timer, 60000);
    _nova_driver_win_timer_arm(&timer, 10);
    expect_wake();

    _nova_driver_win_timer_arm(&timer, 1000);
    _nova_driver_win_timer_arm(&timer, 60000);
    require(WaitForSingleObject(wake_event, 1250) == WAIT_TIMEOUT,
            "Rearm to a later deadline retained the previous deadline");

    _nova_driver_win_timer_arm(&timer, 1000);
    _nova_driver_win_timer_cancel(&timer);
    require(WaitForSingleObject(wake_event, 1250) == WAIT_TIMEOUT,
            "A canceled poll timer published a wake");

    _nova_driver_win_timer_arm(&timer, 10);
    expect_wake();
    _nova_driver_win_timer_arm(&timer, 60000);
#endif
    // Close with an outstanding timer, then close again. The event used by
    // the waiter can be destroyed only after the join.
    _nova_driver_win_timer_close(&timer);
    _nova_driver_win_timer_close(&timer);
    require(timer.timer == NULL, "Timer survived shutdown");
    require(WaitForSingleObject(wake_event, 0) == WAIT_TIMEOUT, "Unexpected wake at shutdown");
    CloseHandle(wake_event);
    puts("driver poll timer ok");
    return 0;
}
