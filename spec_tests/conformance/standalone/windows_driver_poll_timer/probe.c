// SPDX-License-Identifier: MIT OR Apache-2.0
#include <uv.h>
#include <stdio.h>
#include <stdlib.h>

#ifdef NOVA_PROBE_NO_HIGHRES
// Model an OS that rejects the public high-resolution creation flag.
static HANDLE WINAPI reject_highres(LPSECURITY_ATTRIBUTES attrs, LPCWSTR name,
                                    DWORD flags, DWORD access) {
    (void)attrs;
    (void)name;
    (void)flags;
    (void)access;
    SetLastError(ERROR_INVALID_PARAMETER);
    return NULL;
}
#define CreateWaitableTimerExW reject_highres
#endif

#ifdef NOVA_PROBE_ARM_FAILURE
static BOOL WINAPI reject_arm(HANDLE timer, const LARGE_INTEGER* due, LONG period,
                              PTIMERAPCROUTINE callback, LPVOID context, BOOL resume) {
    (void)timer;
    (void)due;
    (void)period;
    (void)callback;
    (void)context;
    (void)resume;
    SetLastError(ERROR_INVALID_PARAMETER);
    return FALSE;
}
#define SetWaitableTimer reject_arm
#endif

#include "../../../../compiler-codegen/nova_rt/driver_win_timer.h"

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

#ifndef NOVA_PROBE_NO_HIGHRES
#ifndef NOVA_PROBE_ARM_FAILURE
static void expect_wake(void) {
    require(WaitForSingleObject(wake_event, 5000) == WAIT_OBJECT_0,
            "The poll timer did not publish a wake");
}
#endif
#endif

int main(void) {
    NovaDriverWinTimer timer = {0};
    wake_event = CreateEventW(NULL, FALSE, FALSE, NULL);
    require(wake_event != NULL, "Cannot create probe event");
    _nova_driver_win_timer_init(&timer, wake);
#ifdef NOVA_PROBE_NO_HIGHRES
    require(timer.timer == NULL, "Unsupported high-resolution timer must leave the fallback active");
    _nova_driver_win_timer_arm(&timer, 1);
    _nova_driver_win_timer_cancel(&timer);
#else
    require(timer.timer != NULL, "This probe needs Windows high-resolution timers");
#ifdef NOVA_PROBE_ARM_FAILURE
    _nova_driver_win_timer_arm(&timer, 1);
    require(timer.timer == NULL, "Failed arm must stop the waiter and leave the fallback active");
    _nova_driver_win_timer_cancel(&timer);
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
